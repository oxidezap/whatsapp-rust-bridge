/**
 * The published `WhatsAppEvent` union, pinned entry by entry: every wire name is
 * a consumer's `switch` label, and the union is generated, so a typo in the
 * table publishes a different event rather than failing to compile.
 *
 * Run: bun run build && bun test tests/event-union.test.ts
 */

import { test, expect } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import * as ts from "../scripts/typescript-api";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const DECLARATIONS = join(ROOT, "dist", "whatsapp_rust_bridge.d.ts");

/** Wire name -> the `data` type the union declares for it. */
const PUBLISHED: Record<string, string> = {
  receipt: "Receipt",
  server_ack: "ServerAck",
  undecryptable_message: "UndecryptableMessage",
  chat_presence: "ChatPresenceUpdate",
  presence: "PresenceUpdate",
  picture_update: "PictureUpdate",
  user_about_update: "UserAboutUpdate",
  contact_updated: "ContactUpdated",
  contact_number_changed: "ContactNumberChanged",
  contact_sync_requested: "ContactSyncRequested",
  group_update: "GroupUpdate",
  self_push_name_updated: "SelfPushNameUpdated",
  offline_sync_preview: "OfflineSyncPreview",
  offline_sync_completed: "OfflineSyncCompleted",
  offline_sync_interrupted: "OfflineSyncInterrupted",
  dirty_state: "{ dirty_type: DirtyType; timestamp?: number | null }",
  device_list_update: "DeviceListUpdate",
  identity_change: "IdentityChange",
  business_status_update: "BusinessStatusUpdate",
  temporary_ban: "TemporaryBan",
  connect_failure: "ConnectFailure",
  stream_error: "StreamError",
  disappearing_mode_changed: "DisappearingModeChanged",
  newsletter_live_update: "NewsletterLiveUpdate",
  incoming_call: "IncomingCall",
  missed_call: "MissedCall",
  call_ended_elsewhere: "CallEndedElsewhere",
  mex_notification: "MexNotification",
  reachout_timelock_update: "ReachoutTimelockUpdate",
  pairing_code_refresh: "PairingCodeRefresh",
  pair_passkey_request: "PairPasskeyRequest",
  pair_passkey_confirmation: "PairPasskeyConfirmation",
  pair_passkey_error: "PairPasskeyError",
  app_state_sync_failed: "AppStateSyncFailed",
  contact_removed: "ContactRemoved",
  pairing_qr_codes_exhausted: "PairingQrCodesExhausted",
  client_expiration_changed: "ClientExpirationChanged",
  scheduled_message_revealed: "ScheduledMessageRevealed",
  scheduled_message_posted: "ScheduledMessagePosted",
  chat_theme_update: "ChatThemeUpdate",
  device_agent_update: "DeviceAgentUpdate",
  chat_assignment_update: "ChatAssignmentUpdate",
  username_set: "UsernameSet",
  username_delete: "UsernameDelete",
  own_username_update:
    "{ lid: Jid; info?: { username?: string | null; state?: string | null; context?: string | null } | null; from?: Jid | null; stanza_id?: string | null; offline?: string | null }",
  contact_update: "ContactUpdate",
  pin_update: "PinUpdate",
  mute_update: "MuteUpdate",
  archive_update: "ArchiveUpdate",
  lock_chat_update: "LockChatUpdate",
  star_update: "StarUpdate",
  mark_chat_as_read_update: "MarkChatAsReadUpdate",
  delete_chat_update: "DeleteChatUpdate",
  clear_chat_update: "ClearChatUpdate",
  user_status_mute_update: "UserStatusMuteUpdate",
  delete_message_for_me_update: "DeleteMessageForMeUpdate",
  label_edit_update: "LabelEditUpdate",
  label_sublist_update: "LabelSublistUpdate",
  label_association_update: "LabelAssociationUpdate",
  message_label_association_update: "MessageLabelAssociationUpdate",
  quick_reply_update: "QuickReplyUpdate",
  disable_link_previews_update: "DisableLinkPreviewsUpdate",
  call_log_sync: "CallLogSync",
  call_log_history: "CallLogHistory",
  favorite_sticker_update: "FavoriteStickerUpdate",
  remove_recent_sticker_update: "RemoveRecentStickerUpdate",
  favorites_update: "FavoritesUpdate",
  status_privacy_update: "StatusPrivacyUpdate",
  unarchive_chats_setting_update: "UnarchiveChatsSettingUpdate",
  note_edit_update: "NoteEditUpdate",
  connected: "Record<string, never>",
  disconnected: "Record<string, never>",
  qr: "{ code: string; timeout: number }",
  pairing_code: "{ code: string; timeout: number }",
  pair_success: "{ id: string; lid: string; business_name: string; platform: string }",
  pair_error: "{ id: string; lid: string; business_name: string; platform: string; error: string }",
  logged_out: "{ on_connect: boolean; reason: string }",
  message: "{ message: Record<string, unknown>; info: MessageInfo & { is_view_once: boolean } }",
  notification: "{ tag: string; attrs: Record<string, string>; content?: unknown }",
  stream_replaced: "Record<string, never>",
  qr_scanned_without_multidevice: "Record<string, never>",
  client_outdated: "Record<string, never>",
  raw_node: "{ tag: string; attrs: Record<string, string>; content?: unknown }",
  history_sync: "import('./proto-types.js').proto.IHistorySync & { syncType: number; chunkOrder?: number; progress?: number; peerDataRequestSessionId?: string }",
  pairing_code_error: "PairingCodeError",
  full_history_sync_on_demand_response: "FullHistorySyncOnDemandResponse",
};

function typeTokens(text: string): string {
  const scanner = ts.createScanner(true, ts.LanguageVariant.Standard, text);
  const parts: string[] = [];
  for (let kind = scanner.scan(); kind !== ts.SyntaxKind.EndOfFile; kind = scanner.scan()) parts.push(scanner.getTokenText());
  return parts.join("");
}

async function publishedUnion(): Promise<Record<string, string>> {
  const source = await ts.createSourceFile("surface.d.ts", readFileSync(DECLARATIONS, "utf8"));
  const declaration = source.statements.find(s => ts.isTypeAliasDeclaration(s) && s.name.text === "WhatsAppEvent") as ts.TypeAliasDeclaration | undefined;
  expect(declaration, "dist declares no WhatsAppEvent union").toBeDefined();
  expect(ts.isUnionTypeNode(declaration!.type)).toBe(true);
  const entries: Record<string, string> = {};
  for (const entry of (declaration!.type as ts.UnionTypeNode).types) {
    expect(ts.isTypeLiteralNode(entry)).toBe(true);
    const fields = (entry as ts.TypeLiteralNode).members;
    const type = fields.find(f => f.name?.getText(source) === "type") as ts.PropertySignature;
    const data = fields.find(f => f.name?.getText(source) === "data") as ts.PropertySignature;
    expect(fields.length).toBe(2);
    expect(ts.isLiteralTypeNode(type.type!)).toBe(true);
    const literal = (type.type as ts.LiteralTypeNode).literal;
    expect(ts.isStringLiteral(literal)).toBe(true);
    entries[(literal as ts.StringLiteral).text] = typeTokens(data.type!.getText(source));
  }
  return entries;
}

test("every published event keeps its wire name and payload type", async () => {
  expect(
    existsSync(DECLARATIONS),
    "dist/whatsapp_rust_bridge.d.ts is absent \u2014 run `bun run build` first",
  ).toBe(true);

  expect(await publishedUnion()).toEqual(Object.fromEntries(Object.entries(PUBLISHED).map(([name, type]) => [name, typeTokens(type)])));
});
