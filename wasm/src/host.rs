//! The protocol's network and clock, supplied by the JavaScript host. Neo's
//! TypeScript layer passes a `NeoHost` (src/host.ts) that opens TCP connections
//! with Node's `net` module. WebAssembly has no sockets or clock of its own.

use std::{rc::Rc, sync::Arc, time::Duration};

use anyhow::{Result, anyhow, ensure};
use js_sys::{Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use wechat_protocol::transport::{
    AsyncByteStream, Clock, ProtocolTransport, ReadOutcome, StreamTransport, TaskSpawner,
    TransportError, TransportFuture,
};

#[wasm_bindgen]
extern "C" {
    /// Network and time for the protocol. Rejected promises carry a `code` of
    /// `"timeout"`, `"interrupted"` or `"disconnected"`.
    pub type NeoHost;

    /// Open a TCP connection and resolve to its stream ID.
    #[wasm_bindgen(method, catch)]
    fn connect(this: &NeoHost, host: &str, port: u16, timeout_ms: f64) -> Result<Promise, JsValue>;

    /// Resolve to 1..=maxBytes bytes, `null` at the end of the stream, or
    /// `undefined` when nothing arrived before the timeout.
    #[wasm_bindgen(method, catch)]
    fn read(
        this: &NeoHost,
        stream: u32,
        max_bytes: u32,
        timeout_ms: f64,
    ) -> Result<Promise, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn write(
        this: &NeoHost,
        stream: u32,
        bytes: &Uint8Array,
        timeout_ms: f64,
    ) -> Result<Promise, JsValue>;

    /// Close the stream at once; never waits.
    #[wasm_bindgen(method)]
    fn close(this: &NeoHost, stream: u32);

    /// Milliseconds from a clock that never goes backwards.
    #[wasm_bindgen(method, js_name = monotonicMs)]
    fn monotonic_ms(this: &NeoHost) -> f64;

    #[wasm_bindgen(method, js_name = unixTimeMs)]
    fn unix_time_ms(this: &NeoHost) -> f64;

    #[wasm_bindgen(method, catch)]
    fn sleep(this: &NeoHost, ms: f64) -> Result<Promise, JsValue>;
}

/// A protocol transport over the host's TCP and clock. Account work detaches
/// onto the JavaScript event loop, so a dropped call never strands a request.
#[allow(
    clippy::arc_with_non_send_sync,
    reason = "ProtocolTransport takes Arcs; WebAssembly runs on one thread"
)]
pub fn transport(host: NeoHost) -> ProtocolTransport {
    let host = Rc::new(host);
    ProtocolTransport::from_streams(
        Arc::new(HostStreams(host.clone())),
        Arc::new(HostClock(host)),
    )
    .with_spawner(Arc::new(EventLoop))
}

fn millis(duration: Duration) -> f64 {
    duration.as_millis() as f64
}

/// The protocol decides retries from the transport error kind, so host
/// failures keep it instead of becoming plain text.
fn host_error(error: JsValue) -> anyhow::Error {
    let code = Reflect::get(&error, &JsValue::from_str("code"))
        .ok()
        .and_then(|code| code.as_string());
    anyhow::Error::new(match code.as_deref() {
        Some("timeout") => TransportError::Timeout,
        Some("interrupted") => TransportError::Interrupted,
        _ => TransportError::Disconnected,
    })
}

async fn settle(promise: Result<Promise, JsValue>) -> Result<JsValue> {
    JsFuture::from(promise.map_err(host_error)?)
        .await
        .map_err(host_error)
}

struct HostStreams(Rc<NeoHost>);

impl StreamTransport for HostStreams {
    fn connect<'a>(
        &'a self,
        host: &'a str,
        port: u16,
        timeout: Duration,
    ) -> TransportFuture<'a, Result<Box<dyn AsyncByteStream>>> {
        Box::pin(async move {
            let id = settle(self.0.connect(host, port, millis(timeout)))
                .await?
                .as_f64()
                .ok_or_else(|| anyhow!("The host returned no stream ID"))?;
            Ok(Box::new(HostStream {
                host: self.0.clone(),
                id: id as u32,
                open: true,
            }) as Box<dyn AsyncByteStream>)
        })
    }
}

struct HostStream {
    host: Rc<NeoHost>,
    id: u32,
    open: bool,
}

impl AsyncByteStream for HostStream {
    fn read<'a>(
        &'a mut self,
        buf: &'a mut [u8],
        timeout: Duration,
    ) -> TransportFuture<'a, Result<ReadOutcome>> {
        Box::pin(async move {
            let max = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            let value = settle(self.host.read(self.id, max, millis(timeout))).await?;
            if value.is_undefined() {
                return Ok(ReadOutcome::TimedOut);
            }
            if value.is_null() {
                return Ok(ReadOutcome::Eof);
            }
            let bytes: Uint8Array = value
                .dyn_into()
                .map_err(|_| anyhow!("The host returned no bytes"))?;
            let length = bytes.length() as usize;
            ensure!(
                (1..=buf.len()).contains(&length),
                "The host returned {length} bytes for a {}-byte read",
                buf.len()
            );
            bytes.copy_to(&mut buf[..length]);
            Ok(ReadOutcome::Bytes(length))
        })
    }

    fn write_all<'a>(
        &'a mut self,
        buf: &'a [u8],
        timeout: Duration,
    ) -> TransportFuture<'a, Result<()>> {
        Box::pin(async move {
            // A copy outside WebAssembly memory, which can move while the write is pending.
            let bytes = Uint8Array::from(buf);
            settle(self.host.write(self.id, &bytes, millis(timeout))).await?;
            Ok(())
        })
    }

    fn close<'a>(&'a mut self) -> TransportFuture<'a, Result<()>> {
        Box::pin(async move {
            if std::mem::take(&mut self.open) {
                self.host.close(self.id);
            }
            Ok(())
        })
    }
}

impl Drop for HostStream {
    fn drop(&mut self) {
        if self.open {
            self.host.close(self.id);
        }
    }
}

struct HostClock(Rc<NeoHost>);

impl Clock for HostClock {
    fn monotonic_ms(&self) -> u64 {
        self.0.monotonic_ms() as u64
    }

    fn unix_time_ms(&self) -> Result<u64> {
        Ok(self.0.unix_time_ms() as u64)
    }

    fn sleep<'a>(&'a self, duration: Duration) -> TransportFuture<'a, ()> {
        Box::pin(async move {
            let _ = settle(self.0.sleep(millis(duration))).await;
        })
    }
}

struct EventLoop;

impl TaskSpawner for EventLoop {
    fn spawn(&self, task: TransportFuture<'static, ()>) {
        wasm_bindgen_futures::spawn_local(task);
    }
}
