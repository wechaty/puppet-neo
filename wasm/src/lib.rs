#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
//! Neo's WeChat session, compiled to WebAssembly. The protocol runs here; the
//! JavaScript host supplies TCP connections and the clock (see `host`).

use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use wechat_protocol::{
    AccountInterrupted, AsyncPushConnection, DeviceProfile, LoginAttempt, LoginStatus,
    NativeClient, NativeOptions, Service, ServiceRejected, TextSendOptions, is_session_rejected,
    transport::ProtocolTransport, wire,
};

#[cfg(target_arch = "wasm32")]
mod host;
mod messages;

use messages::text_messages;

const DEVICE_NAME: &str = "Puppet Neo";
/// Error text TypeScript receives when WeChat no longer accepts this session.
const SESSION_ENDED: &str = "Neo session ended by WeChat";

/// WeChat rejected the session's credentials and rejected one renewal.
#[derive(Debug)]
struct SessionEnded;

impl std::fmt::Display for SessionEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SESSION_ENDED)
    }
}

impl std::error::Error for SessionEnded {}

#[derive(Default)]
struct Session {
    transport: Option<ProtocolTransport>,
    attempt: Option<LoginAttempt>,
    /// Owns the accepted credentials after login; account requests share it.
    account: Option<NativeClient>,
    incoming: Option<AsyncPushConnection>,
    received_cursor: Vec<u8>,
}

#[derive(Default, Serialize)]
struct SelfProfile {
    nickname: Option<String>,
    alias: Option<String>,
    avatar: Option<String>,
}

enum Operation {
    StartLogin,
    PollLogin,
    Heartbeat,
    PollIncoming,
    Sync { scene: u32 },
    SendText { destination: String, text: String },
    LookupSelf,
    Logout,
    Close,
}

impl Operation {
    fn stage(&self) -> &'static str {
        match self {
            Operation::StartLogin => "start QR login",
            Operation::PollLogin => "check or complete QR login",
            Operation::Heartbeat => "check session heartbeat",
            Operation::PollIncoming => "wait for incoming message notifications",
            Operation::Sync { .. } => "read a sync page",
            Operation::SendText { .. } => "prepare a text send",
            Operation::LookupSelf => "look up the account profile",
            Operation::Logout => "log out",
            Operation::Close => "close the session",
        }
    }
}

/// The error text TypeScript receives. When WeChat answered, it adds the service
/// and its code, or why the account stopped. It never contains credentials or
/// message content.
fn failure_message(stage: &str, error: &anyhow::Error) -> String {
    if error.is::<SessionEnded>() {
        SESSION_ENDED.into()
    } else if let Some(rejected) = ServiceRejected::find(error) {
        format!("Neo could not {stage}: {rejected}")
    } else if let Some(reason) = AccountInterrupted::find(error) {
        format!("Neo could not {stage}: {reason}")
    } else {
        format!("Neo could not {stage}")
    }
}

fn options() -> NativeOptions {
    NativeOptions {
        timeout: Duration::from_secs(10),
        ..Default::default()
    }
}

fn transport(session: &Session) -> Result<ProtocolTransport> {
    session.transport.clone().context("No network host")
}

async fn run(session: &mut Session, operation: Operation) -> Result<Value> {
    match operation {
        Operation::StartLogin => {
            ensure!(
                session.account.is_none() && session.attempt.is_none(),
                "Login already started"
            );
            let device = DeviceProfile::generate("UnifiedPCLinux x86_64".into())?;
            let attempt = NativeClient::with_transport(options(), transport(session)?)?
                .start_qr_login_async(device, DEVICE_NAME)
                .await?;
            let output = json!({ "png": STANDARD.encode(&attempt.qr_png) });
            session.attempt = Some(attempt);
            Ok(output)
        }
        Operation::PollLogin => {
            let transport = transport(session)?;
            let attempt = session
                .attempt
                .as_mut()
                .ok_or_else(|| anyhow!("No login attempt"))?;
            let client = NativeClient::with_transport(options(), transport.clone())?;
            let status = match client.poll_login_async(attempt).await {
                Ok(status) => status,
                Err(error) if wechat_protocol::is_retryable_login_poll_error(&error) => {
                    return Ok(json!({ "status": "retry" }));
                }
                Err(error) => return Err(error),
            };
            if status == LoginStatus::Approved {
                let mut attempt = session.attempt.take().expect("issued challenge");
                let state = client.complete_login_async(&mut attempt).await?;
                let result = json!({ "status": "completed", "username": state.own_username });
                session.account = Some(NativeClient::from_account_with_transport(
                    state,
                    options(),
                    transport,
                )?);
                return Ok(result);
            }
            Ok(json!({ "status": status }))
        }
        Operation::Heartbeat => {
            let beat = read_session(session, async |session| heartbeat(session).await).await?;
            Ok(
                json!({ "sync": beat.selector & 7 != 0, "intervalMs": beat.next_interval.clamp(30, 180) * 1000 }),
            )
        }
        Operation::PollIncoming => {
            let connection = session
                .incoming
                .as_mut()
                .context("No incoming connection")?;
            match connection.poll(Duration::from_secs(1)).await {
                Ok(notification) => Ok(json!(
                    notification.is_some_and(|hint| hint.command == 24 && hint.selector & 7 != 0)
                )),
                Err(error) if account_ended(&error) => Err(error),
                Err(_) => {
                    // The notification socket closed. Reconnect and let one
                    // heartbeat decide whether WeChat still accepts the session.
                    session.incoming = None;
                    let beat =
                        read_session(session, async |session| heartbeat(session).await).await?;
                    Ok(json!(beat.selector & 7 != 0))
                }
            }
        }
        Operation::Sync { scene } => {
            read_session(session, async |session| sync(session, scene).await).await
        }
        Operation::SendText { destination, text } => {
            let transport = transport(session)?;
            let account = session
                .account
                .as_ref()
                .ok_or_else(|| anyhow!("No active session"))?;
            let created_at = transport.clock.unix_time_secs()?;
            let client_id = u32::from_le_bytes(wechat_protocol::crypto::random::<4>()?).max(1);
            // Validate locally before the operation is allowed to reach transport.
            wire::text_send_request(&destination, &text, created_at, client_id)?;
            let send = TextSendOptions {
                created_at,
                client_message_id: client_id,
                source: None,
            };
            Ok(submit_once(
                account.send_text(&destination, &text, send).await,
            ))
        }
        Operation::LookupSelf => lookup_self(session).await,
        Operation::Logout => {
            session.incoming = None;
            let account = session.account.take().context("No active session")?;
            // Reserving the logout stops new account requests before submission.
            let reply = account.prepare_logout()?.submit().await?;
            Ok(json!({ "accepted": reply.accepted }))
        }
        Operation::Close => {
            if let Some(account) = session.account.take() {
                account.stop()?;
            }
            *session = Session {
                transport: session.transport.take(),
                ..Default::default()
            };
            Ok(Value::Null)
        }
    }
}

async fn connection(session: &mut Session) -> Result<&mut AsyncPushConnection> {
    if session.incoming.is_none() {
        let account = session.account.as_ref().context("No active session")?;
        session.incoming = Some(account.open_push_connection().await?);
    }
    session.incoming.as_mut().context("No incoming connection")
}

async fn heartbeat(session: &mut Session) -> Result<wire::Heartbeat> {
    let cursor = session.received_cursor.clone();
    connection(session).await?.heartbeat(&cursor).await
}

async fn sync(session: &mut Session, scene: u32) -> Result<Value> {
    let own = session
        .account
        .as_ref()
        .context("No active session")?
        .account_identity()?
        .own_username;
    let cursor = session.received_cursor.clone();
    let batch = connection(session).await?.sync(&cursor, scene).await?;
    let messages = text_messages(batch.commands, &own);
    session.received_cursor = batch.cursor;
    Ok(json!({ "messages": messages, "continuation": batch.continuation }))
}

/// Read-only session work. Sends never use this.
async fn read_session<T>(
    session: &mut Session,
    operation: impl AsyncFnMut(&mut Session) -> Result<T>,
) -> Result<T> {
    recover(
        session,
        operation,
        async |session| {
            let account = session.account.clone().context("No active session")?;
            account.renew_session(DEVICE_NAME).await
        },
        // A new socket is needed after a failure and after a renewal, because a
        // socket cannot adopt newer credentials.
        |session| session.incoming = None,
    )
    .await
}

/// Repeat read-only work after recovering from one socket failure and one
/// credential rejection. A socket failure reconnects, so the next attempt shows
/// whether WeChat still accepts the session; signing the device out from the
/// phone can close the socket before any service code arrives. A rejection
/// renews the credentials once, and a rejected renewal or a second rejection
/// ends the session. Other service codes and a stopped account are returned.
async fn recover<S, T>(
    session: &mut S,
    mut operation: impl AsyncFnMut(&mut S) -> Result<T>,
    mut renew: impl AsyncFnMut(&mut S) -> Result<()>,
    reconnect: impl Fn(&mut S),
) -> Result<T> {
    let mut reconnected = false;
    let mut renewed = false;
    loop {
        let error = match operation(session).await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        if is_session_rejected(&error) {
            if renewed {
                return Err(error.context(SessionEnded));
            }
            renewed = true;
            if let Err(renewal) = renew(session).await {
                return Err(if renewal_rejected(&renewal) {
                    renewal.context(SessionEnded)
                } else {
                    renewal
                });
            }
            reconnect(session);
        } else if !reconnected && reconnectable(&error) {
            reconnected = true;
            reconnect(session);
        } else {
            return Err(error);
        }
    }
}

/// The account was stopped or handed off here, so reconnecting cannot help.
fn account_ended(error: &anyhow::Error) -> bool {
    matches!(
        AccountInterrupted::find(error),
        Some(AccountInterrupted::Stopped | AccountInterrupted::Transferred)
    )
}

/// No service code came back, so the socket may be gone.
fn reconnectable(error: &anyhow::Error) -> bool {
    ServiceRejected::find(error).is_none() && !account_ended(error)
}

fn renewal_rejected(error: &anyhow::Error) -> bool {
    is_session_rejected(error)
        || ServiceRejected::find(error)
            .is_some_and(|rejected| rejected.service == Service::AutomaticAuthentication)
}

async fn lookup_self(session: &mut Session) -> Result<Value> {
    let account = session.account.as_ref().context("No active session")?;
    let own = account.account_identity()?.own_username;
    let lookup = account.lookup_contacts(std::slice::from_ref(&own)).await?;
    let present = |value: Option<String>| value.filter(|text| !text.is_empty());
    let profile = lookup
        .contacts
        .into_iter()
        .find(|contact| contact.username == own)
        .map(|contact| SelfProfile {
            nickname: present(contact.nickname),
            alias: present(contact.alias),
            avatar: present(contact.large_avatar_url).or(present(contact.small_avatar_url)),
        })
        .unwrap_or_default();
    Ok(json!(profile))
}

/// The outcome of one send. A lost answer is uncertain, never retried.
fn submit_once(sent: Result<wire::TextSendResult>) -> Value {
    match sent {
        Ok(result)
            if result.accepted
                && result.returned_destination_matches
                && result.returned_client_id_matches =>
        {
            json!({ "status": "accepted", "serverMessageId": result.server_message_id })
        }
        Ok(result)
            if !result.accepted
                && (result.outer_code != 0
                    || result.returned_destination_matches
                        && result.returned_client_id_matches
                        && result.item_code.is_some_and(|code| code != 0)) =>
        {
            json!({ "status": "rejected" })
        }
        _ => json!({ "status": "uncertain" }),
    }
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use super::{Operation, Session, failure_message, host, run};
    use futures::lock::Mutex;
    use js_sys::Promise;
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::future_to_promise;

    /// One WeChat session. Operations run one at a time, in call order, and
    /// resolve to JSON text.
    #[wasm_bindgen]
    pub struct NeoSession {
        session: Rc<Mutex<Session>>,
    }

    #[wasm_bindgen]
    impl NeoSession {
        #[wasm_bindgen(constructor)]
        pub fn new(host: host::NeoHost) -> Self {
            Self {
                session: Rc::new(Mutex::new(Session {
                    transport: Some(host::transport(host)),
                    ..Default::default()
                })),
            }
        }

        #[wasm_bindgen(js_name = startLogin)]
        pub fn start_login(&self) -> Promise {
            self.task(Operation::StartLogin)
        }

        #[wasm_bindgen(js_name = pollLogin)]
        pub fn poll_login(&self) -> Promise {
            self.task(Operation::PollLogin)
        }

        pub fn heartbeat(&self) -> Promise {
            self.task(Operation::Heartbeat)
        }

        pub fn sync(&self, scene: u32) -> Promise {
            self.task(Operation::Sync { scene })
        }

        #[wasm_bindgen(js_name = pollIncoming)]
        pub fn poll_incoming(&self) -> Promise {
            self.task(Operation::PollIncoming)
        }

        #[wasm_bindgen(js_name = sendText)]
        pub fn send_text(&self, destination: String, text: String) -> Promise {
            self.task(Operation::SendText { destination, text })
        }

        #[wasm_bindgen(js_name = lookupSelf)]
        pub fn lookup_self(&self) -> Promise {
            self.task(Operation::LookupSelf)
        }

        pub fn logout(&self) -> Promise {
            self.task(Operation::Logout)
        }

        pub fn close(&self) -> Promise {
            self.task(Operation::Close)
        }
    }

    impl NeoSession {
        fn task(&self, operation: Operation) -> Promise {
            let session = self.session.clone();
            future_to_promise(async move {
                let stage = operation.stage();
                let mut session = session.lock().await;
                match run(&mut session, operation).await {
                    Ok(output) => Ok(JsValue::from_str(&output.to_string())),
                    Err(error) => Err(js_sys::Error::new(&failure_message(stage, &error)).into()),
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn lost_send_response_is_uncertain() {
        let result = submit_once(Err(anyhow!("lost acknowledgment")));
        assert_eq!(result["status"], "uncertain");
    }

    fn rejected(service: Service, code: i32) -> anyhow::Error {
        anyhow::Error::new(ServiceRejected::new(service, code))
    }

    /// Run `recover` over scripted attempts and renewals, recording each step.
    fn scripted_recovery(
        attempts: Vec<Result<&'static str>>,
        renewal: Result<()>,
    ) -> (Result<&'static str>, Vec<&'static str>) {
        let mut attempts = attempts.into_iter();
        let mut renewal = Some(renewal);
        let mut steps = vec![];
        let result = block_on(recover(
            &mut steps,
            async |steps| {
                steps.push("attempt");
                attempts.next().expect("an attempt was scripted")
            },
            async |steps| {
                steps.push("renew");
                renewal.take().expect("one renewal was scripted")
            },
            |steps| steps.push("reconnect"),
        ));
        (result, steps)
    }

    #[test]
    fn a_socket_closed_by_phone_sign_out_ends_the_session() {
        // Signing the device out from the phone closed the socket during sync. The
        // reconnected sync is rejected, and so is the renewal.
        let (result, steps) = scripted_recovery(
            vec![
                Err(anyhow!("connection closed").context("read a sync page")),
                Err(rejected(Service::Sync, -13)),
            ],
            Err(rejected(Service::AutomaticAuthentication, -100)),
        );
        let error = result.unwrap_err();
        assert!(error.is::<SessionEnded>());
        assert_eq!(failure_message("read a sync page", &error), SESSION_ENDED);
        assert_eq!(steps, ["attempt", "reconnect", "attempt", "renew"]);
    }

    #[test]
    fn a_reconnect_or_a_renewal_lets_read_only_work_continue() {
        let (result, steps) =
            scripted_recovery(vec![Err(anyhow!("connection reset")), Ok("page")], Ok(()));
        assert_eq!(result.unwrap(), "page");
        assert_eq!(steps, ["attempt", "reconnect", "attempt"]);

        let (result, steps) = scripted_recovery(
            vec![Err(rejected(Service::Heartbeat, -13)), Ok("page")],
            Ok(()),
        );
        assert_eq!(result.unwrap(), "page");
        assert_eq!(steps, ["attempt", "renew", "reconnect", "attempt"]);
    }

    #[test]
    fn a_rejection_after_renewal_ends_the_session() {
        let (result, steps) = scripted_recovery(
            vec![
                Err(rejected(Service::NativeEnvelope, -13)),
                Err(rejected(Service::Sync, -13)),
            ],
            Ok(()),
        );
        assert!(result.unwrap_err().is::<SessionEnded>());
        assert_eq!(steps, ["attempt", "renew", "reconnect", "attempt"]);
    }

    #[test]
    fn a_failed_renewal_ends_the_session_only_when_wechat_rejects_it() {
        let (result, _) = scripted_recovery(
            vec![Err(rejected(Service::Sync, -13))],
            Err(rejected(Service::NativeEnvelope, -13)),
        );
        assert!(result.unwrap_err().is::<SessionEnded>());

        let (result, _) = scripted_recovery(
            vec![Err(rejected(Service::Sync, -13))],
            Err(anyhow!("connection reset")),
        );
        assert!(!result.unwrap_err().is::<SessionEnded>());
    }

    #[test]
    fn other_codes_a_stopped_account_and_a_second_socket_failure_are_returned() {
        let (result, steps) = scripted_recovery(vec![Err(rejected(Service::Sync, -1))], Ok(()));
        let error = result.unwrap_err();
        assert!(!error.is::<SessionEnded>());
        assert_eq!(
            failure_message("read a sync page", &error),
            "Neo could not read a sync page: Sync service returned -1"
        );
        assert_eq!(steps, ["attempt"]);

        let stopped = anyhow::Error::new(AccountInterrupted::Stopped).context("Account is stopped");
        let (result, steps) = scripted_recovery(vec![Err(stopped)], Ok(()));
        assert_eq!(
            failure_message("read a sync page", &result.unwrap_err()),
            "Neo could not read a sync page: Account stopped"
        );
        assert_eq!(steps, ["attempt"]);

        let (result, steps) = scripted_recovery(
            vec![
                Err(anyhow!("connection reset")),
                Err(anyhow!("connection reset")),
            ],
            Ok(()),
        );
        assert_eq!(
            failure_message("read a sync page", &result.unwrap_err()),
            "Neo could not read a sync page"
        );
        assert_eq!(steps, ["attempt", "reconnect", "attempt"]);
    }

    #[test]
    fn only_typed_session_rejections_count() {
        // The crate's typed rejection decides; matching text alone never ends a session.
        assert!(!is_session_rejected(&anyhow!("Sync service returned -13")));
        assert!(!is_session_rejected(&rejected(Service::Sync, -130)));
        assert!(!is_session_rejected(&rejected(Service::CdnDownload, -13)));
        assert!(renewal_rejected(&rejected(
            Service::AutomaticAuthentication,
            -100
        )));
        assert!(!renewal_rejected(&rejected(Service::Avatar, -100)));
        assert!(!renewal_rejected(&anyhow!("connection reset")));
    }

    #[test]
    fn closing_without_a_session_resets_state() {
        let mut session = Session {
            received_cursor: vec![1, 2, 3],
            ..Default::default()
        };
        assert_eq!(
            block_on(run(&mut session, Operation::Close)).unwrap(),
            Value::Null
        );
        assert!(session.received_cursor.is_empty());
        assert!(block_on(run(&mut session, Operation::LookupSelf)).is_err());
        assert!(block_on(run(&mut session, Operation::Logout)).is_err());
        assert!(block_on(run(&mut session, Operation::StartLogin)).is_err());
    }
}
