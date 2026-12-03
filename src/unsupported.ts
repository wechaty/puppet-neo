import { Puppet, throwUnsupportedError } from 'wechaty-puppet'

/**
 * Wechaty Puppet 2.0 declares every Puppet API method abstract. Neo supports QR login and
 * text messages so far, so the APIs it doesn't support yet throw the Puppet's own
 * unsupported-API error. PuppetNeo overrides each one as it gains support.
 */
export abstract class PuppetUnsupported extends Puppet {
  override async contactSelfName(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactSelfQRCode(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactSelfSignature(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactAlias(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactAvatar(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactPhone(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactCorporationRemark(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactDescription(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async contactList(..._: unknown[]): Promise<never> { return throwUnsupportedError() }

  override async roomMemberList(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomMemberRawPayload(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomMemberRawPayloadParser(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomAdd(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomAvatar(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomCreate(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomDel(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomList(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomQRCode(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomQuit(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomTopic(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomRawPayload(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomRawPayloadParser(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomAnnounce(..._: unknown[]): Promise<never> { return throwUnsupportedError() }

  override async friendshipAccept(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async friendshipAdd(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async friendshipSearchPhone(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async friendshipSearchHandle(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async friendshipRawPayload(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async friendshipRawPayloadParser(..._: unknown[]): Promise<never> { return throwUnsupportedError() }

  override async tagContactAdd(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async tagContactDelete(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async tagContactList(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async tagContactRemove(..._: unknown[]): Promise<never> { return throwUnsupportedError() }

  override async roomInvitationAccept(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomInvitationRawPayload(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async roomInvitationRawPayloadParser(..._: unknown[]): Promise<never> { return throwUnsupportedError() }

  override async conversationReadMark(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageContact(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageFile(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageImage(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageMiniProgram(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageUrl(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageLocation(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageForward(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageSendContact(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageSendFile(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageSendLocation(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageSendMiniProgram(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageSendUrl(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
  override async messageRecall(..._: unknown[]): Promise<never> { return throwUnsupportedError() }
}
