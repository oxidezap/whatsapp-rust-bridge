//! Full WhatsApp client running in WASM.
//!
//! Wraps `whatsapp_rust::Client` with JS-provided adapters for
//! transport (WebSocket), storage (InMemory/JS), and HTTP (fetch).

// The conversion helpers here are shared by the per-domain modules below, so
// turning a domain off leaves the ones only it called unused. That is the
// feature working, not a defect — but the allow is scoped to exactly the builds
// where it is expected, so the default build still reports a helper that has
// genuinely lost its last caller.
#![cfg_attr(
    not(all(
        feature = "client-business",
        feature = "client-chat-actions",
        feature = "client-chat-theme",
        feature = "client-contacts",
        feature = "client-groups",
        feature = "client-media",
        feature = "client-newsletter",
        feature = "client-signal",
    )),
    allow(dead_code)
)]

use futures::channel::oneshot;
use log::info;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;
use whatsapp_rust::wacore::types::events::{Event, EventHandler, LazyHistorySync};
use whatsapp_rust::wacore_binary::jid::Jid;
use whatsapp_rust::{wacore, wacore_binary, waproto};

use crate::js_backend;
use crate::js_http::JsHttpClientAdapter;
use crate::js_keys;
use crate::js_time;
use crate::js_transport::JsTransportFactory;
use crate::runtime::WasmRuntime;
use crate::wire_batch::{
    BatchBuffer, CrossedBatch, EVENT_SEGMENT_KIND_MESSAGE, EVENT_SEGMENT_KIND_RECEIPT,
    EVENT_SEGMENT_KIND_SERVER_ACK, EventWireEnvelope, MessageWireBatch, PackedEventBatch,
    ReceiptWireBatch, ServerAckWireBatch,
};

// ---------------------------------------------------------------------------
// TypeScript type declarations
// ---------------------------------------------------------------------------

// These opaque host types reference declarations generated directly from the
// core Serde schema. They add no runtime DTO or conversion implementation; the
// method boundary below deserializes/serializes the core types themselves.
#[wasm_bindgen(typescript_custom_section)]
const _TS_BINARY_NODE: &str = r#"
/** Neutral binary stanza representation accepted by the client boundary. */
export interface BinaryNode {
  tag: string;
  attrs: Record<string, string>;
  content?: BinaryNode[] | string | Uint8Array;
}
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "BinaryNode")]
    pub type JsBinaryNode;

    #[wasm_bindgen(typescript_type = "BinaryNode[]")]
    pub type JsBinaryNodeArray;

    #[wasm_bindgen(typescript_type = "UsyncQuery")]
    pub type JsUsyncQuery;

    #[wasm_bindgen(typescript_type = "UsyncResponse")]
    pub type JsUsyncResponse;
}

// ---------------------------------------------------------------------------
// Event definition — SINGLE SOURCE OF TRUTH
// ---------------------------------------------------------------------------
//
// `bridge_events!` generates BOTH from one definition:
//   1. The TypeScript `WhatsAppEvent` union type (typescript_custom_section)
//   2. The `event_to_js` Rust dispatch function
//
// To add a new serializable event: add ONE line in `serialize { }`.
// To add a new special event: add in `special { }` AND handle in `event_to_js_special`.

/// Helper: generates one WhatsAppEvent TS union variant line.
macro_rules! ev {
    ($name:literal, $ts_type:literal) => {
        concat!("  | { type: '", $name, "'; data: ", $ts_type, " }\n")
    };
}

thread_local! {
    /// Event names and the proto-field keys beside them, interned once per
    /// thread alongside the envelope keys in [`crate::js_keys`]. Bounded by the
    /// event enum.
    static INTERNED_NAMES: RefCell<HashMap<&'static str, JsValue>> =
        RefCell::new(HashMap::new());
}

fn interned(name: &'static str) -> JsValue {
    INTERNED_NAMES.with(|cache| {
        cache
            .borrow_mut()
            .entry(name)
            .or_insert_with(|| JsValue::from_str(name))
            .clone()
    })
}

fn make_js_event(event_type: &'static str, data: &JsValue) -> Result<JsValue, JsValue> {
    let event = js_sys::Object::new();
    js_keys::set(&event, &js_keys::EVENT_TYPE_KEY, &interned(event_type))?;
    js_keys::set(&event, &js_keys::EVENT_DATA_KEY, data)?;
    Ok(event.into())
}

/// Serializes a result type across the `Ts<T>` boundary for a
/// `BridgeError`-returning method. Failure here means our own already-typed
/// result struct refused to serialize, which is not a caller mistake — so
/// unlike a deserialization failure (mapped per call site to
/// `InvalidArgument` with the argument's name) this always becomes
/// `Internal`.
pub(crate) fn to_ts<T>(value: T) -> Result<Ts<T>, crate::errors::BridgeError>
where
    T: Tsify + serde::Serialize,
{
    value
        .into_ts()
        .map_err(|e| crate::errors::internal(e.to_string()))
}

/// [`to_ts`] over an `Option` — absence stays absent, `Some` goes through the
/// same boundary conversion.
fn to_ts_opt<T>(value: Option<T>) -> Result<Option<Ts<T>>, crate::errors::BridgeError>
where
    T: Tsify + serde::Serialize,
{
    value.map(to_ts).transpose()
}

/// [`to_ts`] over a `Vec` — `Ts<Vec<T>>` isn't a thing tsify supports (only
/// `Vec<Ts<T>>` implements the wasm-bindgen vector ABI), so each element
/// converts on its own.
fn to_ts_vec<T>(values: Vec<T>) -> Result<Vec<Ts<T>>, crate::errors::BridgeError>
where
    T: Tsify + serde::Serialize,
{
    values.into_iter().map(to_ts).collect()
}

// Borrowed projections keep existing serializer policies out of the event match.
trait EventPayloadProjection {
    fn project_payload(&self) -> Result<JsValue, JsValue>;
}

impl<T: serde::Serialize> EventPayloadProjection for T {
    fn project_payload(&self) -> Result<JsValue, JsValue> {
        crate::proto::to_js_value(self)
    }
}

trait EventProtoProjection {
    fn project_proto(&self) -> Result<JsValue, JsValue>;
}

impl<T: serde::Serialize> EventProtoProjection for T {
    fn project_proto(&self) -> Result<JsValue, JsValue> {
        crate::camel_serializer::to_js_value_camel_preserve_top_level_presence(self)
    }
}

macro_rules! bridge_events {
    (
        serialize {
            $( $variant:ident => $name:literal => $ts_type:literal ),* $(,)?
        }
        serialize_with_proto {
            $( $pvariant:ident => $pname:literal => $pts_type:literal => $pfield:ident ),* $(,)?
        }
        special {
            $( $xvariant:ident => $xname:literal => $xts:literal ),* $(,)?
        }
    ) => {
        // Generate WhatsAppEvent TypeScript type
        #[wasm_bindgen(typescript_custom_section)]
        const _TS_WHATSAPP_EVENT: &str = concat!(
            "export type WhatsAppEvent =\n",
            $( ev!($name, $ts_type), )*
            $( ev!($pname, $pts_type), )*
            $( ev!($xname, $xts), )*
            ";\n",
        );

        /// Every core `Event` variant this bridge carries across, by whichever
        /// path carries it.
        #[cfg(test)]
        const DISPATCHED_EVENT_VARIANTS: &[&str] = &[
            $( stringify!($variant), )*
            $( stringify!($pvariant), )*
            $( stringify!($xvariant), )*
        ];

        // Select borrowed operations before calling either existing projection.
        fn event_to_js(event: &Event) -> Result<JsValue, JsValue> {
            let (event_type, payload, proto): (
                &'static str,
                &dyn EventPayloadProjection,
                Option<(&'static str, &dyn EventProtoProjection)>,
            ) = match event {
                $( Event::$variant(data) => ($name, data, None), )*
                $( Event::$pvariant(data) => (
                    $pname,
                    data,
                    Some((stringify!($pfield), &data.$pfield)),
                ), )*
                other => return event_to_js_special(other),
            };
            let mut data = payload.project_payload()?;
            if let Some((field, projection)) = proto {
                let value = projection.project_proto()?;
                data = set_event_proto_field(data, field, value)?;
            }
            make_js_event(event_type, &data)
        }
    };
}

// Share the interning/set/error tail without duplicating it in each proto arm.
#[inline(never)]
fn set_event_proto_field(
    value: JsValue,
    field: &'static str,
    proto: JsValue,
) -> Result<JsValue, JsValue> {
    js_sys::Reflect::set(&value, &interned(field), &proto)?;
    Ok(value)
}

#[cfg(test)]
mod proto_event_tail_controls {
    use super::{interned, make_js_event, set_event_proto_field};
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn shared_tail_keeps_object_identity_omission_and_event_envelope() {
        let value: JsValue = js_sys::Object::new().into();
        js_sys::Reflect::set(&value, &"snake_case_name".into(), &"kept".into()).unwrap();
        let result = set_event_proto_field(value.clone(), "message", JsValue::UNDEFINED)
            .expect("same payload object");
        assert_eq!(result, value);
        assert!(!js_sys::Reflect::has(&result, &"absent_name".into()).unwrap());
        assert!(js_sys::Reflect::has(&result, &"message".into()).unwrap());
        assert!(
            js_sys::Reflect::get(&result, &"message".into())
                .unwrap()
                .is_undefined()
        );
        let envelope = make_js_event("control", &result).unwrap();
        assert_eq!(
            js_sys::Reflect::get(&envelope, &"type".into()).unwrap(),
            JsValue::from_str("control")
        );
        assert_eq!(
            js_sys::Reflect::get(&envelope, &"data".into()).unwrap(),
            value
        );
        assert_eq!(
            js_sys::Reflect::get(&result, &"snake_case_name".into()).unwrap(),
            JsValue::from_str("kept")
        );
    }

    #[test]
    fn shared_tail_keeps_the_native_reflect_exception() {
        let expected =
            js_sys::Reflect::set(&JsValue::NULL, &interned("message"), &JsValue::UNDEFINED)
                .expect_err("the original inline set rejects null");
        let actual = set_event_proto_field(JsValue::NULL, "message", JsValue::UNDEFINED)
            .expect_err("the shared set rejects null too");
        for field in ["name", "message"] {
            assert_eq!(
                js_sys::Reflect::get(&actual, &field.into()).unwrap(),
                js_sys::Reflect::get(&expected, &field.into()).unwrap()
            );
        }
    }
}

bridge_events! {
    serialize {
        // Variant              => "js_name"                       => "TsDataType"
        Receipt                  => "receipt"                       => "Receipt",
        ServerAck                => "server_ack"                    => "ServerAck",
        UndecryptableMessage     => "undecryptable_message"         => "UndecryptableMessage",
        ChatPresence             => "chat_presence"                 => "ChatPresenceUpdate",
        Presence                 => "presence"                      => "PresenceUpdate",
        PictureUpdate            => "picture_update"                => "PictureUpdate",
        UserAboutUpdate          => "user_about_update"             => "UserAboutUpdate",
        ContactUpdated           => "contact_updated"               => "ContactUpdated",
        ContactNumberChanged     => "contact_number_changed"        => "ContactNumberChanged",
        ContactSyncRequested     => "contact_sync_requested"        => "ContactSyncRequested",
        GroupUpdate              => "group_update"                  => "GroupUpdate",
        SelfPushNameUpdated      => "self_push_name_updated"        => "SelfPushNameUpdated",
        OfflineSyncPreview       => "offline_sync_preview"          => "OfflineSyncPreview",
        OfflineSyncCompleted     => "offline_sync_completed"        => "OfflineSyncCompleted",
        OfflineSyncInterrupted   => "offline_sync_interrupted"      => "OfflineSyncInterrupted",
        DirtyState               => "dirty_state"                    => "{ dirty_type: DirtyType; timestamp?: number | null }",
        DeviceListUpdate         => "device_list_update"            => "DeviceListUpdate",
        IdentityChange           => "identity_change"               => "IdentityChange",
        BusinessStatusUpdate     => "business_status_update"        => "BusinessStatusUpdate",
        TemporaryBan             => "temporary_ban"                 => "TemporaryBan",
        ConnectFailure           => "connect_failure"               => "ConnectFailure",
        StreamError              => "stream_error"                  => "StreamError",
        DisappearingModeChanged  => "disappearing_mode_changed"     => "DisappearingModeChanged",
        NewsletterLiveUpdate     => "newsletter_live_update"        => "NewsletterLiveUpdate",
        IncomingCall             => "incoming_call"                 => "IncomingCall",
        MissedCall               => "missed_call"                   => "MissedCall",
        CallEndedElsewhere       => "call_ended_elsewhere"          => "CallEndedElsewhere",
        MexNotification          => "mex_notification"               => "MexNotification",
        ReachoutTimelockUpdate    => "reachout_timelock_update"        => "ReachoutTimelockUpdate",
        PairingCodeRefresh       => "pairing_code_refresh"          => "PairingCodeRefresh",
        PairPasskeyRequest       => "pair_passkey_request"          => "PairPasskeyRequest",
        PairPasskeyConfirmation  => "pair_passkey_confirmation"     => "PairPasskeyConfirmation",
        PairPasskeyError         => "pair_passkey_error"            => "PairPasskeyError",
        AppStateSyncFailed       => "app_state_sync_failed"         => "AppStateSyncFailed",
        ContactRemoved           => "contact_removed"               => "ContactRemoved",
        PairingQrCodesExhausted  => "pairing_qr_codes_exhausted"    => "PairingQrCodesExhausted",
        ClientExpirationChanged  => "client_expiration_changed"     => "ClientExpirationChanged",
        LabelSublistUpdate       => "label_sublist_update"           => "LabelSublistUpdate",
        ScheduledMessageRevealed => "scheduled_message_revealed"     => "ScheduledMessageRevealed",
        ScheduledMessagePosted   => "scheduled_message_posted"       => "ScheduledMessagePosted",
        ChatThemeUpdate          => "chat_theme_update"              => "ChatThemeUpdate",
        DeviceAgentUpdate        => "device_agent_update"            => "DeviceAgentUpdate",
        ChatAssignmentUpdate     => "chat_assignment_update"         => "ChatAssignmentUpdate",
        UsernameSet              => "username_set"                   => "UsernameSet",
        UsernameDelete           => "username_delete"                => "UsernameDelete",
    }
    // Events carrying a protobuf field beside their own. That field crosses in
    // the protobufjs shape its declaration names, keeping an explicit `false` or
    // `0` on the mutation itself — unpin and unarchive are that value.
    serialize_with_proto {
        // Variant                     => "js_name"                         => "TsDataType"                      => proto field
        ContactUpdate                  => "contact_update"                  => "ContactUpdate" => action,
        PinUpdate                      => "pin_update"                      => "PinUpdate" => action,
        MuteUpdate                     => "mute_update"                     => "MuteUpdate" => action,
        ArchiveUpdate                  => "archive_update"                  => "ArchiveUpdate" => action,
        LockChatUpdate                 => "lock_chat_update"                => "LockChatUpdate" => action,
        StarUpdate                     => "star_update"                     => "StarUpdate" => action,
        MarkChatAsReadUpdate           => "mark_chat_as_read_update"        => "MarkChatAsReadUpdate" => action,
        DeleteChatUpdate               => "delete_chat_update"              => "DeleteChatUpdate" => action,
        ClearChatUpdate                => "clear_chat_update"               => "ClearChatUpdate" => action,
        UserStatusMuteUpdate           => "user_status_mute_update"         => "UserStatusMuteUpdate" => action,
        DeleteMessageForMeUpdate       => "delete_message_for_me_update"    => "DeleteMessageForMeUpdate" => action,
        LabelEditUpdate                => "label_edit_update"               => "LabelEditUpdate" => action,
        LabelAssociationUpdate         => "label_association_update"        => "LabelAssociationUpdate" => action,
        MessageLabelAssociationUpdate  => "message_label_association_update" => "MessageLabelAssociationUpdate" => action,
        QuickReplyUpdate               => "quick_reply_update"              => "QuickReplyUpdate" => action,
        DisableLinkPreviewsUpdate      => "disable_link_previews_update"    => "DisableLinkPreviewsUpdate" => action,
        CallLogSync                    => "call_log_sync"                   => "CallLogSync" => record,
        CallLogHistory                 => "call_log_history"                => "CallLogHistory" => record,
        FavoriteStickerUpdate          => "favorite_sticker_update"         => "FavoriteStickerUpdate" => action,
        RemoveRecentStickerUpdate      => "remove_recent_sticker_update"    => "RemoveRecentStickerUpdate" => action,
        FavoritesUpdate                => "favorites_update"                => "FavoritesUpdate" => action,
        StatusPrivacyUpdate            => "status_privacy_update"           => "StatusPrivacyUpdate" => action,
        UnarchiveChatsSettingUpdate    => "unarchive_chats_setting_update"  => "UnarchiveChatsSettingUpdate" => action,
        NoteEditUpdate                 => "note_edit_update"                => "NoteEditUpdate" => action,
    }
    special {
        // Variant                     => "js_name"                         => "TsDataType"
        Connected                      => "connected"                       => "Record<string, never>",
        Disconnected                   => "disconnected"                    => "Record<string, never>",
        PairingQrCode                  => "qr"                              => "{ code: string; timeout: number }",
        PairingCode                    => "pairing_code"                    => "{ code: string; timeout: number }",
        PairSuccess                    => "pair_success"                    => "{ id: string; lid: string; business_name: string; platform: string }",
        PairError                      => "pair_error"                      => "{ id: string; lid: string; business_name: string; platform: string; error: string }",
        LoggedOut                      => "logged_out"                      => "{ on_connect: boolean; reason: string }",
        Messages                       => "message"                         => "{ message: Record<string, unknown>; info: MessageInfo & { is_view_once: boolean } }",
        Notification                   => "notification"                    => "{ tag: string; attrs: Record<string, string>; content?: unknown }",
        StreamReplaced                 => "stream_replaced"                 => "Record<string, never>",
        QrScannedWithoutMultidevice    => "qr_scanned_without_multidevice"  => "Record<string, never>",
        ClientOutdated                 => "client_outdated"                 => "Record<string, never>",
        RawNode                        => "raw_node"                        => "{ tag: string; attrs: Record<string, string>; content?: unknown }",
        // The bridge itself never emits `message`/`history_sync` events — both
        // cross the boundary as wire batches (`onMessageBatch` /
        // `onHistorySyncBatch`). The union entries describe the host-side
        // reconstruction: hosts decode the wire payloads with their own codec
        // and rebuild these shapes for their downstream consumers.
        HistorySync                    => "history_sync"                    => "import('./proto-types').proto.IHistorySync & { syncType: number; chunkOrder?: number; progress?: number; peerDataRequestSessionId?: string }",
        // Special-cased for `backoff`: serializing a `Duration` emits
        // `{ secs, nanos }`, and this bridge crosses one as whole seconds.
        PairingCodeError               => "pairing_code_error"              => "PairingCodeError",
        FullHistorySyncOnDemandResponse => "full_history_sync_on_demand_response" => "FullHistorySyncOnDemandResponse",
        // The username lookup key stays on the explicit getUsername read. This
        // passive event omits it, so a host that logs whole events does not
        // retain the key by default.
        OwnUsernameUpdate        => "own_username_update"            => "{ lid: Jid; info?: { username?: string | null; state?: string | null; context?: string | null } | null; from?: Jid | null; stanza_id?: string | null; offline?: string | null }",
    }
}

/// The core `Event` variants this bridge deliberately does not carry across.
/// Every variant has to appear here or in `DISPATCHED_EVENT_VARIANTS`, so one
/// added upstream cannot be dropped in silence.
#[cfg(test)]
const UNDISPATCHED_EVENT_VARIANTS: &[(&str, &str)] = &[
    (
        "DecryptedPayload",
        "the payload is the bytes, and the bytes are #[serde(skip)] — what would \
         cross is a header with the plaintext missing. Emitted only while a \
         consumer holds a forwarding lease, which this bridge never takes.",
    ),
    (
        "SentFrame",
        "its one field is the marshaled stanza, also #[serde(skip)], so the event \
         would cross as an empty object. Lease-gated like DecryptedPayload.",
    ),
    (
        "RetiredPushNameUpdate",
        "retired upstream: nothing dispatches it and nothing can, and its payload \
         is now an empty struct. The variant survives only to hold its position \
         in the core's index-keyed Serialize format. The current push name is on \
         MessageInfo::push_name.",
    ),
    (
        "EncDecryptFailed",
        "every field crosses, but the core emits nothing while no consumer holds \
         acquire_enc_decrypt_failed_forwarding(). Publishing it would add an \
         event that can never fire; delivering it needs a lease toggle of the \
         kind setRawNodeForwarding is, which is a separate change.",
    ),
    (
        "CompanionCodeRequest",
        "emitted by the mobile primary linking API, which the bridge does not enable",
    ),
];

#[wasm_bindgen(typescript_custom_section)]
const _TS_CLIENT_CONFIG: &str = r#"
export interface WhatsAppClientConfig {
  transport: JsTransportCallbacks;
  httpClient: JsHttpClientConfig;
  onEvent?: WhatsAppEventHandler;
}


/**
 * A packed batch is one flat buffer: header, records and string bytes. Decode it
 * with the matching codec (`decodeMessageWireBatch`, `decodeReceiptWireBatch`,
 * `decodeServerAckWireBatch`), which reads views over the buffer instead of
 * copying. The bare typed array crosses rather than a wrapper object: a message
 * produces up to three batches, so an object per batch is three constructions
 * and three property writes of pure overhead.
 */
export type MessageWireBatch = Uint8Array;
export type ReceiptWireBatch = Uint8Array;
export type ServerAckWireBatch = Uint8Array;

/**
 * Several packed batches in one buffer, each tagged with the kind that names
 * its codec. Split it with `decodeEventWireEnvelope`; every segment is byte for
 * byte the batch its own callback would have received.
 */
export type EventWireEnvelope = Uint8Array;

export type HistorySyncWireBatch = {
  /** Concatenated Conversation protobuf payloads for this bounded batch. */
  conversationData: Uint8Array;
  /** Start offsets into conversationData, followed by its final byte length. */
  conversationOffsets: Uint32Array;
  /**
   * Encoded `proto.HistorySync` carrying every non-conversation field. Present
   * only on the final batch of a chunk.
   */
  remainderData?: Uint8Array;
  syncType: number;
  chunkOrder?: number;
  progress?: number;
  peerDataRequestSessionId?: string;
  batchIndex: number;
  isFinalBatch: boolean;
};

/**
 * Plain functions remain supported for control-plane events (pairing, QR,
 * connection lifecycle); message and history-sync delivery requires the
 * callback-object form above.
 */
export type WhatsAppEventHandler =
  | ((event: WhatsAppEvent) => void)
  | WhatsAppEventCallbacks;



/**
 * Initialize the WASM engine. Call once before creating clients.
 * @param logger Optional pino-compatible logger.
 * @param crypto Optional native crypto callbacks — when provided, AES/HMAC
 *               primitives delegate to the host (e.g. `node:crypto`). Falls
 *               back to the Rust-soft implementation if omitted.
 */
export function initWasmEngine(logger?: any, crypto?: JsCryptoCallbacks): void;

/**
 * The intentionally small metadata view exposed to admission policies.
 * Fields absent in the core are omitted. It does not include the notification's
 * keys or media paths.
 */
export interface HistorySyncAdmissionMetadata {
  syncType?: number;
  chunkOrder?: number;
  progress?: number;
  /**
   * Sender-declared file length. The core does not validate this value.
   * A decimal string preserves the full uint64 range. Use BigInt(fileLength)
   * for numeric comparisons.
   */
  fileLength?: string;
  /** Number of bytes present in the inline payload. */
  inlinePayloadLen?: number;
  peerDataRequestSessionId?: string;
}

export interface ClientPolicies {
  /**
   * Additional exact HTTPS authorities for static media, e.g. "cdn.example:8443".
   * No schemes, paths, wildcards or redirects. The core validates the origin;
   * the HTTP adapter owns TLS trust and must not follow redirects.
   * Captured per client at construction; omitted means no additional hosts.
   */
  additionalStaticMediaHosts?: readonly string[];
  /**
   * Who sends the account's own `available` presence on connect and after the
   * push name sync. With `"automatic"`, the core's default, the core sends it.
   * With `"manual"`, every global presence goes through `sendPresence`.
   * While a companion is available, the phone gets no notifications.
   * Omitted leaves the core's default in place.
   */
  presencePolicy?: "automatic" | "manual";
  /**
   * Synchronously decide whether to accept a history-sync chunk.
    * Only the boolean true accepts. False permanently acknowledges the chunk
    * and prevents retry. Thrown errors and non-boolean results do the same,
    * including Promise results. Do not use this for transient load shedding.
    * The callback runs with this policies object as its receiver.
    * The function is captured at client construction. Mutable state it reads
    * may still change, but replacing the property does not replace the policy.
    * Omitting the callback leaves the core's default admission policy in place.
   */
  historySyncAdmission?(metadata: HistorySyncAdmissionMetadata): boolean;
}

/**
 * Create a full WhatsApp client running in WASM.
 *
 * @param transport_config WebSocket transport callbacks (connect/send/disconnect)
 * @param http_config HTTP client callbacks (execute via fetch)
 * @param on_event Optional typed event sink — receives WhatsApp events in order
 * @param store Optional JS storage callbacks — if provided, enables persistent storage
 * @param cache_config Optional cache TTL/capacity and custom store overrides
 * @param version Optional [major, minor, patch] WhatsApp Web version override
 * @param wanted_pre_key_count Optional pre-key upload batch size (default 812);
 *   clamped to the protocol-safe range at upload time. Smaller batches reduce
 *   memory pressure on embedded/WASM hosts.
 * @param danger_skip_cert_chain_verify Optional testing-only bypass for the
 *   Noise server-cert XEdDSA check, for mock servers that cannot sign a chain
 *   rooted in WhatsApp's issuer. Absent, null or false keeps strict
 *   verification; only an explicit `true` opts in. Anything else rejects the
 *   construction as invalid-argument.
 * @param policies Optional ninth argument. See ClientPolicies; existing calls may omit it.
 */
export function createWhatsAppClient(
  transport_config: JsTransportCallbacks,
  http_config: JsHttpClientConfig,
  on_event?: WhatsAppEventHandler | null,
  store?: JsStoreCallbacks | null,
  cache_config?: CacheConfig | null,
  version?: readonly [number, number, number] | null,
  wanted_pre_key_count?: number | null,
  danger_skip_cert_chain_verify?: boolean | null,
  policies?: ClientPolicies | null,
): Promise<WasmWhatsAppClient>;

/**
 * Create a client whose backend is the socket-owned native store
 * carried by `native_store_owner` instead of a JS store or a fresh
 * ephemeral backend. Exactly one live client may hold an owner at a
 * time; claiming an already-claimed owner rejects construction.
 */
export function createWhatsAppClientWithNativeStore(
  native_store_owner: NativeStoreOwner,
  transport_config: JsTransportCallbacks,
  http_config: JsHttpClientConfig,
  on_event?: WhatsAppEventHandler | null,
  cache_config?: CacheConfig | null,
  version?: readonly [number, number, number] | null,
  wanted_pre_key_count?: number | null,
  danger_skip_cert_chain_verify?: boolean | null,
  policies?: ClientPolicies | null,
): Promise<WasmWhatsAppClient>;


/** Cache entry configuration. */
export interface CacheEntryConfig {
  ttlSecs?: number;
  capacity?: number;
  store?: JsCacheStore;
}



/** Cache configuration — all fields optional. */
export interface CacheConfig {
  store?: JsCacheStore;
  group?: CacheEntryConfig;
  device?: CacheEntryConfig;
  deviceRegistry?: CacheEntryConfig;
  lidPn?: CacheEntryConfig;
  retriedGroupMessages?: CacheEntryConfig;
  recentMessages?: CacheEntryConfig;
  messageRetry?: CacheEntryConfig;
}

"#;

// ---------------------------------------------------------------------------
// JS event handler bridge
// ---------------------------------------------------------------------------

/// Bridges Rust events to a JS callback function via an ordered channel.
///
/// Raw `Arc<Event>`s are sent through an async channel and SERIALIZED in the
/// single consumer loop (not in `handle_event`), which guarantees delivery
/// order (unlike per-event `spawn_local` which does not) AND keeps each
/// serialized JS object tree short-lived: a JsValue is built right before its
/// callback and is collectable right after it returns. Pre-serializing in
/// `handle_event` made every queued event's full JS tree coexist in the
/// channel during bursts (history sync, offline replay) — the surviving
/// objects got tenured into V8's old space, permanently growing heapTotal
/// (committed pages V8 never returns to the OS).
struct JsEventHandler {
    event_tx: async_channel::Sender<Arc<Event>>,
}

crate::wasm_send_sync!(JsEventHandler);

/// Maximum number of consecutive JS callbacks while more bridge work is
/// immediately available. Once the queue drains, `Receiver::recv().await`
/// already yields naturally, so scheduling another macrotask would only add
/// latency and allocations to live traffic.
const EVENT_CALLBACK_BUDGET: u32 = 50;
const EVENT_CHANNEL_CAPACITY: usize = 16_384;
/// Upper bound for object trees handed across the JS/WASM boundary at once.
/// This is a host-boundary resource limit shared by every batched event path,
/// not a WhatsApp protocol rule.
pub(crate) const EVENT_BATCH_CAPACITY: usize = 32;
/// Whether an isolated live message spends one cooperative I/O turn trying to
/// collect an adjacent frame before dispatching. Measured: disabling it drops
/// coalescing to 1.00 messages per batch and the extra batches cost more than
/// the saved macrotask.
const MESSAGE_SINGLETON_COLLECT_TURN: bool = true;
/// History conversations expand into dozens of JS objects each. A smaller
/// boundary limits each synchronous callback's object tree. The whole chunk is
/// drained without admitting more I/O; one macrotask yield happens only after
/// its compressed event has been released.
const HISTORY_SYNC_BATCH_MAX_CONVERSATIONS: usize = 16;
/// Keep the packed wire buffer within one linear-memory page when entries are
/// small enough. A single larger conversation remains indivisible and is sent
/// alone; the count ceiling still bounds tiny-entry callback latency.
const HISTORY_SYNC_BATCH_MAX_BYTES: usize = crate::WASM_PAGE_BYTES;
include!("wasm_client/generated/events.rs");

const HISTORY_SYNC_CONVERSATION_TYPES_FIELD: &str = "historySyncConversationTypes";

#[inline]
fn history_sync_wire_batch_should_flush(
    conversation_count: usize,
    buffered_bytes: usize,
    next_conversation_bytes: usize,
) -> bool {
    conversation_count >= HISTORY_SYNC_BATCH_MAX_CONVERSATIONS
        || (buffered_bytes != 0
            && buffered_bytes.saturating_add(next_conversation_bytes)
                > HISTORY_SYNC_BATCH_MAX_BYTES)
}

#[inline]
fn history_sync_wire_batch_next_capacity(current: usize, required: usize) -> usize {
    if current >= required {
        return current;
    }

    if current == 0 && required != 0 {
        // Estimate a complete batch from the first observed entry. Stay
        // strictly below the byte ceiling so allocator metadata/rounding does
        // not turn a page-sized request into a two-page `memory.grow`.
        let sub_page_budget = HISTORY_SYNC_BATCH_MAX_BYTES.saturating_sub(1);
        let estimated_count =
            (sub_page_budget / required).clamp(1, HISTORY_SYNC_BATCH_MAX_CONVERSATIONS);
        return required.saturating_mul(estimated_count);
    }

    // Preserve amortized geometric growth while a doubled buffer stays inside
    // the batch budget. Near the limit, reserve only the observed payload: a
    // speculative full-page allocation can itself force `memory.grow`.
    current
        .checked_mul(2)
        .filter(|&doubled| doubled >= required && doubled <= HISTORY_SYNC_BATCH_MAX_BYTES)
        .unwrap_or(required)
}

/// Whether `value` defers work the way the borrow contract forbids.
///
/// Thenable rather than `instanceof Promise`: the latter is realm-local, so it
/// would clear a promise built in another realm, and it would clear a bare
/// thenable. Both defer the host's decode past the callback, which is the thing
/// being checked for. Functions count, being objects that can carry a `then`.
/// Reached only when the callback returned one of those, which a conforming
/// `void` callback never does.
pub(crate) fn is_thenable(value: &JsValue) -> bool {
    (value.is_object() || value.is_function())
        && js_sys::Reflect::get(value, &"then".into()).is_ok_and(|then| then.is_function())
}

/// A callback that handed back something promise-like has not decoded inside
/// its call: its decodes land later, in an order the writer cannot see. The
/// packed tables span batches and are only sound in delivery order, so this
/// gives them up rather than let one host read another batch's strings. It is
/// separate from the borrow contract — a copying callback is welcome to keep
/// the buffer, but not to decode it out of order.
///
/// This is reactive, and it cannot reach the batch already handed over: that
/// one went out with a header written before the violation was visible, and if
/// the host decodes it after a later batch it reads that batch's table. The
/// bound is one batch, the one the host mishandled, and every batch after it
/// is safe under any ordering — which is the best a check downstream of
/// delivery can do. Making the in-flight batch safe too would mean every batch
/// carrying every value always, which is the cost this whole change removes.
///
/// A callback that threw is handled by the caller: the batch may not have been
/// read at all, which is a roll, not a permanent revocation.
fn note_batch_deferred(kind: &str, result: &Result<JsValue, JsValue>) {
    if result.as_ref().is_ok_and(is_thenable) {
        crate::wire_batch::revoke_packed_tables();
        log::error!(
            "JS {kind} batch callback returned something promise-like; the cross-batch string table is off for the rest of the session"
        );
    }
}

/// Registered delivery for one packed batch kind: the copying callback and,
/// when the host opted in, the borrowing one.
#[derive(Default)]
struct PackedBatchChannelState {
    copying: Option<js_sys::Function>,
    borrowing: Option<js_sys::Function>,
}

impl PackedBatchChannelState {
    /// The registered sink. Opting in replaces the copying callback rather than
    /// supplementing it, so a host never has to keep both in step.
    fn target(&self) -> Option<&js_sys::Function> {
        self.borrowing.as_ref().or(self.copying.as_ref())
    }

    fn is_registered(&self) -> bool {
        self.target().is_some()
    }

    /// Whether the next batch may cross in the shared buffer. Nothing between
    /// this and [`Self::call`] can change the answer: the dispatch loop does
    /// not await in between.
    fn borrows(&self) -> bool {
        self.borrowing.is_some() && !crate::wire_batch::borrowed_batches_revoked()
    }

    fn buffer(&self) -> BatchBuffer {
        if self.borrows() {
            BatchBuffer::Borrowed
        } else {
            BatchBuffer::Owned
        }
    }

    /// Deliver a batch crossed in the buffer [`Self::buffer`] picked.
    ///
    /// A borrowing callback that hands back something promise-like, or throws,
    /// has not finished with the window it was given, so the borrow is revoked.
    /// Revoking here, after that call and before the shared buffer is written
    /// again, is what keeps the window that callback kept from ever being
    /// rewritten. Every borrowed delivery is checked, not just the first: a
    /// callback that goes async down only one of its branches is precisely the
    /// one a single check would clear and then miss.
    fn call(&self, receiver: &JsValue, kind: &str, batch: &JsValue) -> Result<JsValue, JsValue> {
        let borrowed = self.borrows();
        let result = self
            .target()
            .expect("packed callback checked before dispatch")
            .call1(receiver, batch);
        // A callback that threw did not finish with the window either.
        let deferred = result.as_ref().map_or(true, is_thenable);
        if borrowed && deferred {
            crate::wire_batch::revoke_borrowed_batches();
            log::error!(
                "{kind} borrowing batch callback did not consume the batch synchronously; falling back to a buffer per batch"
            );
        }
        // Borrowing or not, a deferred decode reorders this kind's table.
        note_batch_deferred(kind, &result);
        result
    }
}

impl JsEventCallbacks {
    fn optional_history_sync_conversation_types(
        receiver: &JsValue,
    ) -> Result<Option<u128>, crate::errors::BridgeError> {
        let value = js_sys::Reflect::get(receiver, &HISTORY_SYNC_CONVERSATION_TYPES_FIELD.into())
            .map_err(|_| {
            crate::errors::invalid_arg("on_event", "could not read historySyncConversationTypes")
        })?;
        if value.is_null() || value.is_undefined() {
            return Ok(None);
        }
        if !js_sys::Array::is_array(&value) {
            return Err(crate::errors::invalid_arg(
                "on_event.historySyncConversationTypes",
                "must be an array of non-negative integer sync types",
            ));
        }

        let mut types = 0u128;
        for value in js_sys::Array::from(&value).iter() {
            let Some(value) = value.as_f64() else {
                return Err(crate::errors::invalid_arg(
                    "on_event.historySyncConversationTypes",
                    "entries must be non-negative integer sync types",
                ));
            };
            if !value.is_finite()
                || value.fract() != 0.0
                || value < 0.0
                || value >= f64::from(u128::BITS)
            {
                return Err(crate::errors::invalid_arg(
                    "on_event.historySyncConversationTypes",
                    format!("entries must be integers in 0..{}", u128::BITS),
                ));
            }
            types |= 1u128 << value as u32;
        }
        Ok(Some(types))
    }

    fn call_event(&self, event: &JsValue) -> Result<JsValue, JsValue> {
        self.on_event.call1(&self.receiver, event)
    }

    fn call_history_sync_batch(&self, batch: &JsValue) -> Result<JsValue, JsValue> {
        debug_assert!(self.on_history_sync_batch.is_some());
        self.on_history_sync_batch
            .as_ref()
            .expect("history-sync callback checked before dispatch")
            .call1(&self.receiver, batch)
    }

    fn call_message_batch(&self, batch: &JsValue) -> Result<JsValue, JsValue> {
        debug_assert!(self.on_message_batch.is_some());
        let result = self
            .on_message_batch
            .as_ref()
            .expect("message callback checked before dispatch")
            .call1(&self.receiver, batch);
        note_batch_deferred("message", &result);
        result
    }

    fn supports_history_sync_batching(&self) -> bool {
        self.on_history_sync_batch.is_some()
    }

    fn supports_message_wire_batching(&self) -> bool {
        self.on_message_batch.is_some()
    }

    fn call_event_batch(&self, batch: &JsValue) -> Result<JsValue, JsValue> {
        debug_assert!(self.on_event_batch.is_some());
        let result = self
            .on_event_batch
            .as_ref()
            .expect("event-envelope callback checked before dispatch")
            .call1(&self.receiver, batch);
        note_batch_deferred("event envelope", &result);
        result
    }

    /// Whether this event's batch may be buffered into an envelope: only the
    /// kinds the host declared a packed callback for, since an envelope segment
    /// is the same buffer that callback would have received.
    fn buffers_into_envelope(&self, event: &Event) -> bool {
        match event {
            Event::Messages(_) => self.supports_message_wire_batching(),
            Event::Receipt(_) => self.receipt_channel.is_registered(),
            Event::ServerAck(_) => self.server_ack_channel.is_registered(),
            _ => false,
        }
    }

    fn wants_history_sync_conversations(&self, sync_type: i32) -> bool {
        let Some(types) = self.history_sync_conversation_types else {
            return true;
        };
        let Ok(sync_type) = u32::try_from(sync_type) else {
            return false;
        };
        sync_type < u128::BITS && types & (1u128 << sync_type) != 0
    }
}

#[derive(Default)]
struct EventDispatchBudget {
    consecutive_callbacks: u32,
}

impl EventDispatchBudget {
    /// Record one callback and report whether the consumer should yield.
    ///
    /// `work_remains` covers both another message in the current core batch
    /// and an event already queued behind it. An empty queue resets the burst:
    /// the next `recv().await` is the cooperative yield.
    fn record(&mut self, work_remains: bool) -> bool {
        if !work_remains {
            self.consecutive_callbacks = 0;
            return false;
        }

        self.consecutive_callbacks += 1;
        if self.consecutive_callbacks < EVENT_CALLBACK_BUDGET {
            return false;
        }

        self.consecutive_callbacks = 0;
        true
    }

    fn reset(&mut self) {
        self.consecutive_callbacks = 0;
    }
}

/// The wire encoders are process-wide and outlive the batch they build, so
/// every suspension point in the dispatch path has to find them empty: a
/// half-filled encoder would leak its events into whatever batch is built after
/// the resumption, silently and without an error.
fn debug_assert_encoders_empty() {
    debug_assert!(MessageWireBatch::with_encoder(|encoder| encoder.is_empty()));
    debug_assert!(ReceiptWireBatch::with_encoder(|encoder| encoder.is_empty()));
    debug_assert!(ServerAckWireBatch::with_encoder(
        |encoder| encoder.is_empty()
    ));
}

/// Yield a macrotask so I/O callbacks (WebSocket, storage) can run.
async fn yield_to_io() {
    debug_assert_encoders_empty();
    crate::runtime::set_timeout_0().await;
}

/// Where a finished batch goes.
///
/// Without `onEventBatch` each batch crosses on its own, exactly as before.
/// With it, the batches an adjacent run of events produces are buffered and
/// cross together: a live message, its receipt and its ack cost one crossing
/// and one callback instead of three. Only what the dispatch loop already
/// pulled out of the channel is ever buffered, so nothing waits for anything.
struct BatchDelivery {
    envelope: Option<EventWireEnvelope>,
}

impl BatchDelivery {
    fn new(callbacks: &JsEventCallbacks) -> Self {
        Self {
            envelope: callbacks
                .on_event_batch
                .is_some()
                .then(EventWireEnvelope::default),
        }
    }

    /// Whether batches are buffered rather than delivered as they are built.
    fn is_open(&self) -> bool {
        self.envelope.as_ref().is_some_and(|e| !e.is_empty())
    }

    /// Events the next segment may carry. A segment is indivisible once built,
    /// so the split has to happen while the batch is still being filled: that
    /// is what keeps a whole envelope inside the boundary's event ceiling
    /// rather than one segment inside it.
    fn segment_capacity(&self) -> usize {
        match &self.envelope {
            Some(envelope) => EVENT_BATCH_CAPACITY
                .saturating_sub(envelope.records())
                .max(1),
            None => EVENT_BATCH_CAPACITY,
        }
    }

    /// Hand over the message encoder's current batch.
    async fn emit_message_batch(
        &mut self,
        callbacks: &JsEventCallbacks,
        budget: &mut EventDispatchBudget,
        work_remains: bool,
    ) {
        let Some(envelope) = self.envelope.as_mut() else {
            let encoded = MessageWireBatch::with_encoder(MessageWireBatch::finish);
            dispatch_message_wire_batch(callbacks, encoded, budget, work_remains).await;
            return;
        };
        MessageWireBatch::with_encoder(|encoder| {
            let records = encoder.len();
            envelope.push_segment(EVENT_SEGMENT_KIND_MESSAGE, records, |out| {
                encoder.write_and_reset(out)
            });
        });
        self.flush_if_full(callbacks, budget, work_remains).await;
    }

    /// Hand over a packed encoder's current batch.
    async fn emit_packed_batch<B: PackedBatchChannel>(
        &mut self,
        callbacks: &JsEventCallbacks,
        budget: &mut EventDispatchBudget,
        work_remains: bool,
    ) {
        let Some(envelope) = self.envelope.as_mut() else {
            let channel = B::channel(callbacks);
            match B::with_encoder(|encoder| encoder.finish(channel.buffer())) {
                Ok(batch) => {
                    if let Err(e) = channel.call(&callbacks.receiver, B::KIND, &batch) {
                        log::warn!("JS {} batch callback threw: {e:?}", B::KIND);
                        crate::wire_batch::invalidate_packed_tables();
                    }
                }
                Err(e) => {
                    log::warn!("{} wire batch materialization failed: {e:?}", B::KIND);
                    crate::wire_batch::invalidate_packed_tables();
                }
            }
            if budget.record(work_remains) {
                yield_to_io().await;
            }
            return;
        };
        B::with_encoder(|encoder| {
            let records = encoder.len();
            envelope.push_segment(B::SEGMENT_KIND, records, |out| encoder.write_and_reset(out));
        });
        self.flush_if_full(callbacks, budget, work_remains).await;
    }

    /// Cross a run that has reached the ceiling, so the next segment starts
    /// from a full budget again.
    async fn flush_if_full(
        &mut self,
        callbacks: &JsEventCallbacks,
        budget: &mut EventDispatchBudget,
        work_remains: bool,
    ) {
        if self
            .envelope
            .as_ref()
            .is_some_and(|e| e.records() >= EVENT_BATCH_CAPACITY)
        {
            self.flush(callbacks, budget, work_remains).await;
        }
    }

    /// Cross whatever is buffered. Called before every suspension point and
    /// before any other callback, so buffering never reorders or delays a
    /// batch past something the host would otherwise have seen after it.
    ///
    /// A lone segment crosses through the callback and the buffer its own kind
    /// negotiated, so a run with nothing to coalesce is delivered exactly as it
    /// would have been without the envelope.
    async fn flush(
        &mut self,
        callbacks: &JsEventCallbacks,
        budget: &mut EventDispatchBudget,
        work_remains: bool,
    ) {
        let Some(envelope) = self.envelope.as_mut() else {
            return;
        };
        if envelope.is_empty() {
            return;
        }
        let lone = envelope
            .lone_segment_kind()
            .map(|kind| (kind, callbacks.channel_of_kind(kind)));
        let buffer = match lone {
            Some((_, Some((_, channel)))) => channel.buffer(),
            // A lone message segment, or an envelope: neither has a borrowing
            // form, because a message decode returns views over the buffer.
            _ => BatchBuffer::Owned,
        };
        let result = match envelope.finish(buffer) {
            CrossedBatch::Single { kind, batch } => match callbacks.channel_of_kind(kind) {
                Some((name, channel)) => channel.call(&callbacks.receiver, name, &batch),
                None => callbacks.call_message_batch(&batch),
            },
            CrossedBatch::Envelope(batch) => callbacks.call_event_batch(&batch),
        };
        if let Err(e) = result {
            log::warn!("JS batch callback threw: {e:?}");
            crate::wire_batch::invalidate_packed_tables();
        }
        if budget.record(work_remains) {
            yield_to_io().await;
        }
    }
}

/// Single consumer loop — guarantees event ordering.
/// Cooperatively yields only while a burst still has queued work.
async fn run_event_consumer(
    callbacks: &JsEventCallbacks,
    event_rx: async_channel::Receiver<Arc<Event>>,
) {
    let mut budget = EventDispatchBudget::default();
    let mut pending_event = None;
    let mut delivery = BatchDelivery::new(callbacks);
    loop {
        let event = match pending_event.take() {
            Some(event) => event,
            None => {
                // Nothing is left to coalesce: the dispatchers hand back their
                // cross-kind lookahead in `pending_event`, so `None` here means
                // their last `try_recv` found the channel empty. Cross before
                // parking rather than holding a run across an idle wait.
                delivery.flush(callbacks, &mut budget, false).await;
                debug_assert_encoders_empty();
                match event_rx.recv().await {
                    Ok(event) => {
                        record_history_event_dequeued(&event);
                        event
                    }
                    Err(_) => break,
                }
            }
        };
        dispatch_event_to_js(
            callbacks,
            event,
            &event_rx,
            &mut pending_event,
            &mut budget,
            &mut delivery,
        )
        .await;
    }
}

impl JsEventHandler {
    fn new(callbacks: JsEventCallbacks) -> Self {
        let (event_tx, event_rx) = async_channel::bounded::<Arc<Event>>(EVENT_CHANNEL_CAPACITY);

        wasm_bindgen_futures::spawn_local(async move {
            run_event_consumer(&callbacks, event_rx).await;
        });

        Self { event_tx }
    }

    fn enqueue(&self, event: Arc<Event>) {
        let history_compressed_bytes = history_event_compressed_bytes(&event);
        if let Some(compressed_bytes) = history_compressed_bytes {
            crate::memory_profile::record_history_event_enqueued(compressed_bytes);
        }
        if let Err(error) = self.event_tx.try_send(event) {
            if let Some(compressed_bytes) = history_compressed_bytes {
                crate::memory_profile::record_history_event_cancelled(compressed_bytes);
            }
            log::warn!("Event channel send failed: {error}");
        }
    }
}

/// Serialize + dispatch one event inside the consumer loop.
async fn dispatch_event_to_js(
    callbacks: &JsEventCallbacks,
    event: Arc<Event>,
    event_rx: &async_channel::Receiver<Arc<Event>>,
    pending_event: &mut Option<Arc<Event>>,
    budget: &mut EventDispatchBudget,
    delivery: &mut BatchDelivery,
) {
    // Anything that is not buffered into the open run has to see it delivered
    // first: the host observes batches in the order the events arrived, and a
    // buffered run must never trail a callback that came after it.
    if !callbacks.buffers_into_envelope(event.as_ref()) {
        delivery
            .flush(callbacks, budget, !event_rx.is_empty())
            .await;
    }

    // HistorySync is split into bounded batches so BOTH peaks are O(batch)
    // instead of O(chunk): the WASM decode peak (decoded protos) and the JS
    // heap peak (each batch's object tree dies before the next is built).
    // The host accumulates the batches (and gates `isLatest` on
    // the final batch). See dispatch_history_sync_batches.
    if let Event::HistorySync(lazy) = event.as_ref() {
        let compressed_bytes = lazy.compressed_bytes().len();
        // Wire batching is the only history-sync boundary: the legacy
        // structured-event path serialized every proto tree through the camel
        // serializer, which kept the whole waproto Serialize graph alive in
        // the binary even for hosts that never used it.
        if !callbacks.supports_history_sync_batching() {
            log::error!(
                "History sync dropped: the event callbacks must provide onHistorySyncBatch"
            );
        } else if let Err(e) = dispatch_history_sync_wire_batches(callbacks, lazy) {
            log::warn!("History sync stream failed: {e}");
        }
        budget.reset();
        // Release the compressed event before yielding to I/O. The next history
        // frame can then reuse its WASM pages, while V8 still gets one collection
        // window between chunks instead of one macrotask per tiny wire batch.
        drop(event);
        crate::memory_profile::record_history_event_completed(compressed_bytes);
        yield_to_io().await;
        return;
    }

    if let Event::Messages(_) = event.as_ref() {
        // Wire batching is the only message boundary: protobuf payloads cross
        // as bytes and the host decodes them with its own codec. The legacy
        // per-message JS-object path serialized the full Message tree through
        // the camel serializer, keeping that Serialize graph alive in the
        // binary for every host.
        if callbacks.supports_message_wire_batching() {
            dispatch_message_events(callbacks, event, event_rx, pending_event, budget, delivery)
                .await;
        } else {
            log::error!("Messages dropped: the event callbacks must provide onMessageBatch");
        }
        return;
    }
    // Optional packed fast paths: receipts and server acks arrive one per
    // stanza at message rate, so a host that opts in receives coalesced
    // typed-array batches instead of one reflected object per event. Hosts
    // without the callbacks keep the generic single-event path below.
    if ReceiptWireBatch::accepts(event.as_ref()) && callbacks.receipt_channel.is_registered() {
        dispatch_packed_events::<ReceiptWireBatch>(
            callbacks,
            event,
            event_rx,
            pending_event,
            budget,
            delivery,
        )
        .await;
        return;
    }
    if ServerAckWireBatch::accepts(event.as_ref()) && callbacks.server_ack_channel.is_registered() {
        dispatch_packed_events::<ServerAckWireBatch>(
            callbacks,
            event,
            event_rx,
            pending_event,
            budget,
            delivery,
        )
        .await;
        return;
    }

    match event_to_js(&event) {
        Ok(js_event) => dispatch_js_value(callbacks, js_event, budget, !event_rx.is_empty()).await,
        Err(e) => log::warn!("Event serialization failed: {e:?}"),
    }
}

/// JS delivery channel for a packed batch kind: which registered callback
/// receives it. Split from `PackedEventBatch` so the batch encoders in
/// `wire_batch` stay independent of the callbacks owner.
trait PackedBatchChannel: PackedEventBatch {
    fn channel(callbacks: &JsEventCallbacks) -> &PackedBatchChannelState;
}

/// Coalesce an adjacent same-kind run into packed batches. The cross-kind
/// lookahead is retained in `pending_event`, preserving exact ordering.
///
/// Unlike the message path there is no collect turn and no minimum run: the
/// encoder's caches persist across batches, so a single event still costs two
/// bytes for each repeated address instead of a rebuilt object graph.
async fn dispatch_packed_events<B: PackedBatchChannel>(
    callbacks: &JsEventCallbacks,
    first_event: Arc<Event>,
    event_rx: &async_channel::Receiver<Arc<Event>>,
    pending_event: &mut Option<Arc<Event>>,
    budget: &mut EventDispatchBudget,
    delivery: &mut BatchDelivery,
) {
    let mut run = vec![first_event];
    while let Ok(next) = event_rx.try_recv() {
        if B::accepts(next.as_ref()) {
            run.push(next);
        } else {
            record_history_event_dequeued(&next);
            *pending_event = Some(next);
            break;
        }
    }

    let total = run.len();
    let mut start = 0;
    while start < total {
        let end = (start + delivery.segment_capacity()).min(total);
        // Encoding borrows the shared encoder; delivery happens after the
        // borrow ends so a re-entrant host cannot observe a half-built batch.
        B::with_encoder(|encoder| {
            encoder.begin();
            for event in &run[start..end] {
                if let Err(e) = encoder.push(event) {
                    log::warn!("{} wire serialization failed: {e:?}", B::KIND);
                }
            }
        });
        start = end;

        let work_remains = start < total || pending_event.is_some() || !event_rx.is_empty();
        delivery
            .emit_packed_batch::<B>(callbacks, budget, work_remains)
            .await;
    }
}

/// Coalesce adjacent message events that are already available in the ordered
/// channel. The bounded JS array caps transient V8/WASM allocation and the
/// non-message lookahead is retained in `pending_event`, preserving exact
/// cross-kind ordering. An isolated live singleton gets at most one explicit
/// I/O turn below; there is no duration-based batching timer.
async fn dispatch_message_events(
    callbacks: &JsEventCallbacks,
    first_event: Arc<Event>,
    event_rx: &async_channel::Receiver<Arc<Event>>,
    pending_event: &mut Option<Arc<Event>>,
    budget: &mut EventDispatchBudget,
    delivery: &mut BatchDelivery,
) {
    // A live message normally reaches this consumer as a singleton before the
    // next WebSocket callback has run, so a same-instant `try_recv` cannot see
    // useful batching work. When there is no backlog, yield exactly one I/O
    // turn (setImmediate on Node/Bun) and then drain what arrived. The typed
    // callback object is the explicit opt-in to this latency/throughput trade;
    // legacy function callbacks never take this path, and an existing core
    // batch/backlog never pays the extra yield.
    let is_singleton = matches!(
        first_event.as_ref(),
        Event::Messages(batch) if batch.len() == 1
    );
    // An open run is undelivered work, so the singleton's premise (nothing else
    // to hand over) does not hold and the extra turn would only delay it.
    if MESSAGE_SINGLETON_COLLECT_TURN && is_singleton && event_rx.is_empty() && !delivery.is_open()
    {
        yield_to_io().await;
    }

    let mut current_event = Some(first_event);
    // The encoder is process-wide and outlives this call, so a run that was
    // cancelled mid-batch could otherwise leak its messages into this one.
    MessageWireBatch::with_encoder(MessageWireBatch::reset);

    loop {
        let event = current_event
            .take()
            .expect("message dispatch always has a current event");
        let Event::Messages(batch) = event.as_ref() else {
            unreachable!("only message events enter the batching path");
        };

        for (index, inbound) in batch.iter().enumerate() {
            let capacity = delivery.segment_capacity();
            let full = MessageWireBatch::with_encoder(|encoder| {
                if let Err(e) = encoder.push(inbound) {
                    log::warn!("Message wire serialization failed: {e:?}");
                }
                encoder.len() >= capacity
            });
            if full {
                let more_in_core_batch = index + 1 < batch.len();
                delivery
                    .emit_message_batch(
                        callbacks,
                        budget,
                        more_in_core_batch || !event_rx.is_empty(),
                    )
                    .await;
            }
        }

        match event_rx.try_recv() {
            Ok(next) => {
                if matches!(next.as_ref(), Event::Messages(_)) {
                    current_event = Some(next);
                } else {
                    record_history_event_dequeued(&next);
                    *pending_event = Some(next);
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let work_remains = pending_event.is_some() || !event_rx.is_empty();
    if MessageWireBatch::with_encoder(|encoder| !encoder.is_empty()) {
        delivery
            .emit_message_batch(callbacks, budget, work_remains)
            .await;
    }
}

async fn dispatch_message_wire_batch(
    callbacks: &JsEventCallbacks,
    batch: Result<JsValue, JsValue>,
    budget: &mut EventDispatchBudget,
    work_remains: bool,
) {
    match batch {
        Ok(batch) => {
            if let Err(e) = callbacks.call_message_batch(&batch) {
                log::warn!("JS message batch callback threw: {e:?}");
                // The batch crossed but nothing says the host read it, and the
                // encoders count a written batch as held. Take it back.
                crate::wire_batch::invalidate_packed_tables();
            }
        }
        Err(e) => {
            log::warn!("Message wire batch materialization failed: {e:?}");
            crate::wire_batch::invalidate_packed_tables();
        }
    }
    if budget.record(work_remains) {
        yield_to_io().await;
    }
}

async fn dispatch_js_value(
    callbacks: &JsEventCallbacks,
    js_event: JsValue,
    budget: &mut EventDispatchBudget,
    work_remains: bool,
) {
    if js_event.is_undefined() {
        return; // unhandled variant, already logged
    }
    if let Err(e) = callbacks.call_event(&js_event) {
        log::warn!("JS event callback threw: {:?}", e);
    }
    if budget.record(work_remains) {
        yield_to_io().await;
    }
}

#[cfg(test)]
mod event_dispatch_budget_tests {
    use super::{
        BatchBuffer, EVENT_CALLBACK_BUDGET, EVENT_CALLBACK_METHOD, EventDispatchBudget,
        HISTORY_SYNC_BATCH_CALLBACK_METHOD, HISTORY_SYNC_BATCH_MAX_BYTES,
        HISTORY_SYNC_BATCH_MAX_CONVERSATIONS, HISTORY_SYNC_CONVERSATION_TYPES_FIELD,
        JsEventCallbacks, MESSAGE_BATCH_CALLBACK_METHOD, RECEIPT_BATCH_BORROWED_CALLBACK_METHOD,
        RECEIPT_BATCH_CALLBACK_METHOD, history_sync_wire_batch_next_capacity,
        history_sync_wire_batch_should_flush,
    };
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn idle_queue_resets_the_burst_without_an_extra_yield() {
        let mut budget = EventDispatchBudget::default();
        for _ in 1..EVENT_CALLBACK_BUDGET {
            assert!(!budget.record(true));
        }

        assert!(!budget.record(false));
        for _ in 1..EVENT_CALLBACK_BUDGET {
            assert!(!budget.record(true));
        }
        assert!(budget.record(true));
    }

    #[test]
    fn sustained_backlog_yields_at_the_configured_budget() {
        let mut budget = EventDispatchBudget::default();
        for _ in 1..EVENT_CALLBACK_BUDGET {
            assert!(!budget.record(true));
        }
        assert!(budget.record(true));
        assert!(!budget.record(true));
    }

    #[test]
    fn wire_batches_are_bounded_by_bytes_but_never_split_one_conversation() {
        assert!(!history_sync_wire_batch_should_flush(
            0,
            0,
            HISTORY_SYNC_BATCH_MAX_BYTES + 1,
        ));
        assert!(!history_sync_wire_batch_should_flush(
            1,
            HISTORY_SYNC_BATCH_MAX_BYTES - 1,
            1,
        ));
        assert!(history_sync_wire_batch_should_flush(
            1,
            HISTORY_SYNC_BATCH_MAX_BYTES,
            1,
        ));
    }

    #[test]
    fn wire_batch_capacity_grows_geometrically_without_crossing_the_byte_budget() {
        let small = HISTORY_SYNC_BATCH_MAX_BYTES / 16;
        let initial_count =
            ((HISTORY_SYNC_BATCH_MAX_BYTES - 1) / small).min(HISTORY_SYNC_BATCH_MAX_CONVERSATIONS);
        let initial = small * initial_count;
        assert_eq!(history_sync_wire_batch_next_capacity(0, small), initial);
        assert_eq!(
            history_sync_wire_batch_next_capacity(initial, initial + 1),
            initial + 1,
        );

        let geometric = HISTORY_SYNC_BATCH_MAX_BYTES / 8;
        assert_eq!(
            history_sync_wire_batch_next_capacity(geometric, geometric + 1),
            geometric * 2,
        );

        let oversized = HISTORY_SYNC_BATCH_MAX_BYTES + 1;
        assert_eq!(
            history_sync_wire_batch_next_capacity(HISTORY_SYNC_BATCH_MAX_BYTES, oversized),
            oversized,
        );
    }

    #[test]
    fn accepts_the_legacy_function_callback() {
        let callback = js_sys::Function::new_no_args("");
        let parsed = JsEventCallbacks::from_js(callback.into()).expect("valid function");
        assert!(!parsed.supports_message_wire_batching());
        assert!(!parsed.supports_history_sync_batching());
        assert!(parsed.wants_history_sync_conversations(-1));
    }

    #[test]
    fn parses_the_message_wire_capability_once() {
        let callbacks = js_sys::Object::new();
        let single = js_sys::Function::new_no_args("");
        let messages = js_sys::Function::new_no_args("");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(EVENT_CALLBACK_METHOD),
            &single,
        )
        .expect("set onEvent");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(MESSAGE_BATCH_CALLBACK_METHOD),
            &messages,
        )
        .expect("set onMessageBatch");

        let parsed = JsEventCallbacks::from_js(callbacks.into()).expect("valid callback object");
        assert!(parsed.supports_message_wire_batching());
        assert!(!parsed.supports_history_sync_batching());
    }

    /// The borrow is negotiated by presence like every other batch capability,
    /// and only the borrowing form turns it on.
    #[test]
    fn parses_the_packed_batch_borrow_opt_in_once() {
        crate::wire_batch::reset_borrowed_batches();
        let build = |method: &str| {
            let callbacks = js_sys::Object::new();
            js_sys::Reflect::set(
                &callbacks,
                &JsValue::from_str(EVENT_CALLBACK_METHOD),
                &js_sys::Function::new_no_args(""),
            )
            .expect("set onEvent");
            js_sys::Reflect::set(
                &callbacks,
                &JsValue::from_str(method),
                &js_sys::Function::new_no_args(""),
            )
            .expect("set the receipt callback");
            JsEventCallbacks::from_js(callbacks.into()).expect("valid callback object")
        };

        let copying = build(RECEIPT_BATCH_CALLBACK_METHOD);
        assert!(copying.receipt_channel.is_registered());
        assert_eq!(copying.receipt_channel.buffer(), BatchBuffer::Owned);
        assert_eq!(copying.server_ack_channel.buffer(), BatchBuffer::Owned);

        let borrowing = build(RECEIPT_BATCH_BORROWED_CALLBACK_METHOD);
        assert!(borrowing.receipt_channel.is_registered());
        assert_eq!(borrowing.receipt_channel.buffer(), BatchBuffer::Borrowed);
        assert!(
            !borrowing.server_ack_channel.is_registered(),
            "opting one kind in enrolled the other"
        );
    }

    #[test]
    fn parses_the_history_sync_wire_capability_once() {
        let callbacks = js_sys::Object::new();
        let single = js_sys::Function::new_no_args("");
        let history = js_sys::Function::new_no_args("");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(EVENT_CALLBACK_METHOD),
            &single,
        )
        .expect("set onEvent");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(HISTORY_SYNC_BATCH_CALLBACK_METHOD),
            &history,
        )
        .expect("set onHistorySyncBatch");

        let parsed = JsEventCallbacks::from_js(callbacks.into()).expect("valid callback object");
        assert!(parsed.supports_history_sync_batching());
        assert!(parsed.wants_history_sync_conversations(5));
    }

    #[test]
    fn parses_history_sync_conversation_interest_once() {
        let callbacks = js_sys::Object::new();
        let single = js_sys::Function::new_no_args("");
        let types = js_sys::Array::new();
        types.push(&JsValue::from(0));
        types.push(&JsValue::from(3));
        types.push(&JsValue::from(6));
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(EVENT_CALLBACK_METHOD),
            &single,
        )
        .expect("set onEvent");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(HISTORY_SYNC_CONVERSATION_TYPES_FIELD),
            &types,
        )
        .expect("set historySyncConversationTypes");

        let parsed = JsEventCallbacks::from_js(callbacks.into()).expect("valid callback object");
        for sync_type in [0, 3, 6] {
            assert!(parsed.wants_history_sync_conversations(sync_type));
        }
        for sync_type in [-1, 1, 2, 4, 5, 7] {
            assert!(!parsed.wants_history_sync_conversations(sync_type));
        }
    }

    #[test]
    fn rejects_a_non_function_batch_capability() {
        let callbacks = js_sys::Object::new();
        let single = js_sys::Function::new_no_args("");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(EVENT_CALLBACK_METHOD),
            &single,
        )
        .expect("set onEvent");
        js_sys::Reflect::set(
            &callbacks,
            &JsValue::from_str(MESSAGE_BATCH_CALLBACK_METHOD),
            &JsValue::from_str("not-a-function"),
        )
        .expect("set invalid onMessageBatch");

        assert!(JsEventCallbacks::from_js(callbacks.into()).is_err());
    }
}

impl EventHandler for JsEventHandler {
    fn handle_event(&self, event: Arc<Event>) {
        self.enqueue(event);
    }
}

#[inline]
fn history_event_compressed_bytes(event: &Event) -> Option<usize> {
    match event {
        Event::HistorySync(lazy) => Some(lazy.compressed_bytes().len()),
        _ => None,
    }
}

#[inline]
fn record_history_event_dequeued(event: &Event) {
    if let Some(compressed_bytes) = history_event_compressed_bytes(event) {
        crate::memory_profile::record_history_event_dequeued(compressed_bytes);
    }
}

const HS_CONVERSATION_DATA_FIELD: &str = "conversationData";
const HS_CONVERSATION_OFFSETS_FIELD: &str = "conversationOffsets";
const HS_REMAINDER_DATA_FIELD: &str = "remainderData";
const HS_BATCH_INDEX_FIELD: &str = "batchIndex";
const HS_FINAL_BATCH_FIELD: &str = "isFinalBatch";

/// Preferred history-sync host boundary: the core performs its existing
/// bounded inflate/framing walk, while the host decodes each conversation wire
/// entry directly into its final object model. This removes the redundant
/// `wire -> owned Rust protobuf -> JS object` intermediate tree. Hosts that do
/// not advertise `onHistorySyncBatch` keep the legacy structured-event path.
fn dispatch_history_sync_wire_batches(
    callbacks: &JsEventCallbacks,
    lazy: &LazyHistorySync,
) -> Result<(), wacore::history_sync::HistorySyncError> {
    crate::memory_profile::record_history_sync(
        lazy.compressed_bytes().len(),
        lazy.decompressed_size(),
    );
    let mut stream = {
        let _scope = crate::memory_profile::enter_scope(
            crate::memory_profile::AllocationScope::HistoryDecode,
        );
        lazy.stream()
    };

    if !callbacks.wants_history_sync_conversations(lazy.sync_type()) {
        loop {
            let has_conversation = {
                let _scope = crate::memory_profile::enter_scope(
                    crate::memory_profile::AllocationScope::HistoryDecode,
                );
                stream.next_conversation_bytes()?.is_some()
            };
            if !has_conversation {
                break;
            }
            crate::memory_profile::record_history_conversation();
        }
        let remainder = {
            let _scope = crate::memory_profile::enter_scope(
                crate::memory_profile::AllocationScope::HistoryDecode,
            );
            stream.remainder()?
        };
        emit_hs_wire_batch(callbacks, lazy, &[], &[0], Some(&remainder), 0, true);
        return Ok(());
    }

    let mut batch_index = 0u32;
    let mut batch_len = 0usize;
    let mut conversation_data = Vec::new();
    let mut conversation_offsets = Vec::with_capacity(HISTORY_SYNC_BATCH_MAX_CONVERSATIONS + 1);
    conversation_offsets.push(0u32);

    loop {
        let wire_bytes = {
            let _scope = crate::memory_profile::enter_scope(
                crate::memory_profile::AllocationScope::HistoryDecode,
            );
            stream.next_conversation_bytes()?
        };
        let Some(wire_bytes) = wire_bytes else {
            break;
        };

        // Seeing one more entry proves the previous full batch was not final.
        // Emit before copying the borrowed entry: its bytes remain valid until
        // the next stream read, and the synchronous callback cannot retain a
        // reference into this reusable Rust buffer.
        if history_sync_wire_batch_should_flush(
            batch_len,
            conversation_data.len(),
            wire_bytes.len(),
        ) {
            emit_hs_wire_batch(
                callbacks,
                lazy,
                &conversation_data,
                &conversation_offsets,
                None,
                batch_index,
                false,
            );
            batch_index += 1;
            batch_len = 0;
            conversation_data.clear();
            conversation_offsets.clear();
            conversation_offsets.push(0);
        }

        crate::memory_profile::record_history_conversation();
        {
            let _scope = crate::memory_profile::enter_scope(
                crate::memory_profile::AllocationScope::HistorySerialize,
            );
            let end = conversation_data
                .len()
                .checked_add(wire_bytes.len())
                .and_then(|end| u32::try_from(end).ok())
                .ok_or_else(|| {
                    wacore::history_sync::HistorySyncError::MalformedProtobuf(
                        "history-sync wire batch exceeds Uint32 offset range".into(),
                    )
                })?;

            // `Vec::extend_from_slice` may geometrically double a nearly-full
            // one-page payload into a two-page allocation. Bound that policy
            // while retaining amortized growth for the smaller prefixes.
            let next_capacity =
                history_sync_wire_batch_next_capacity(conversation_data.capacity(), end as usize);
            if conversation_data.capacity() < next_capacity {
                conversation_data.reserve_exact(next_capacity - conversation_data.len());
            }
            conversation_data.extend_from_slice(wire_bytes);
            conversation_offsets.push(end);
        }
        batch_len += 1;
    }

    let remainder = {
        let _scope = crate::memory_profile::enter_scope(
            crate::memory_profile::AllocationScope::HistoryDecode,
        );
        stream.remainder()?
    };
    emit_hs_wire_batch(
        callbacks,
        lazy,
        &conversation_data,
        &conversation_offsets,
        Some(&remainder),
        batch_index,
        true,
    );
    Ok(())
}

fn emit_hs_wire_batch(
    callbacks: &JsEventCallbacks,
    lazy: &LazyHistorySync,
    conversation_data: &[u8],
    conversation_offsets: &[u32],
    remainder: Option<&waproto::whatsapp::HistorySync>,
    batch_index: u32,
    is_final: bool,
) {
    crate::memory_profile::record_history_batch();
    let batch = {
        let _scope = crate::memory_profile::enter_scope(
            crate::memory_profile::AllocationScope::HistoryEnvelope,
        );
        make_hs_wire_batch(
            lazy,
            conversation_data,
            conversation_offsets,
            remainder,
            batch_index,
            is_final,
        )
    };
    match batch {
        Ok(batch) => {
            let result = {
                let _scope = crate::memory_profile::enter_scope(
                    crate::memory_profile::AllocationScope::HistoryCallback,
                );
                callbacks.call_history_sync_batch(&batch)
            };
            match result {
                Ok(skipped) => {
                    if let Some(skipped) = skipped.as_f64()
                        && skipped.is_finite()
                        && skipped > 0.0
                    {
                        crate::memory_profile::record_history_skipped(
                            (skipped as usize).min(HISTORY_SYNC_BATCH_MAX_CONVERSATIONS),
                        );
                    }
                }
                Err(e) => log::warn!("JS history-sync batch callback threw: {e:?}"),
            }
        }
        Err(e) => log::warn!("History sync wire batch assembly failed: {e:?}"),
    }
}

fn history_sync_batch_data(
    lazy: &LazyHistorySync,
    remainder: Option<&waproto::whatsapp::HistorySync>,
    batch_index: u32,
    is_final: bool,
) -> Result<js_sys::Object, JsValue> {
    // LazyHistorySync owns the canonical notification metadata and its
    // Serialize implementation owns the field names. Keeping that contract in
    // whatsapp-rust means new core metadata automatically crosses the bridge
    // without another manually mirrored field list here.
    let data: js_sys::Object =
        crate::camel_serializer::to_js_value_camel_preserve_top_level_defaults(lazy)?
            .unchecked_into();

    // The non-conversation remainder crosses as one encoded protobuf payload
    // and the host decodes it with its own codec. Reflecting the tree into JS
    // here would keep the whole waproto Serialize graph compiled into the
    // binary just for this field.
    if let Some(remainder) = remainder {
        js_sys::Reflect::set(
            &data,
            &HS_REMAINDER_DATA_FIELD.into(),
            &js_sys::Uint8Array::from(waproto::codec::history_sync_to_vec(remainder).as_slice()),
        )?;
    }
    js_sys::Reflect::set(
        &data,
        &HS_BATCH_INDEX_FIELD.into(),
        &(batch_index as f64).into(),
    )?;
    js_sys::Reflect::set(&data, &HS_FINAL_BATCH_FIELD.into(), &is_final.into())?;
    Ok(data)
}

fn make_hs_wire_batch(
    lazy: &LazyHistorySync,
    conversation_data: &[u8],
    conversation_offsets: &[u32],
    remainder: Option<&waproto::whatsapp::HistorySync>,
    batch_index: u32,
    is_final: bool,
) -> Result<JsValue, JsValue> {
    let data = history_sync_batch_data(lazy, remainder, batch_index, is_final)?;
    js_sys::Reflect::set(
        &data,
        &HS_CONVERSATION_DATA_FIELD.into(),
        &js_sys::Uint8Array::from(conversation_data),
    )?;
    js_sys::Reflect::set(
        &data,
        &HS_CONVERSATION_OFFSETS_FIELD.into(),
        &js_sys::Uint32Array::from(conversation_offsets),
    )?;
    Ok(data.into())
}

/// Handles Event variants that need special serialization (no data, named
/// fields, multi-field payloads, or pre-processing).
fn event_to_js_special(event: &Event) -> Result<JsValue, JsValue> {
    let empty = || JsValue::from(js_sys::Object::new());

    let (event_type, data) = match event {
        Event::Connected(_) => ("connected", empty()),
        Event::Disconnected(_) => ("disconnected", empty()),
        Event::QrScannedWithoutMultidevice(_) => ("qr_scanned_without_multidevice", empty()),
        Event::ClientOutdated(_) => ("client_outdated", empty()),
        Event::StreamReplaced(_) => ("stream_replaced", empty()),
        Event::PairingQrCode(qr) => {
            let d = js_sys::Object::new();
            js_sys::Reflect::set(&d, &"code".into(), &qr.code.as_str().into())?;
            js_sys::Reflect::set(&d, &"timeout".into(), &(qr.timeout.as_secs() as f64).into())?;
            ("qr", d.into())
        }
        Event::PairingCode(pairing) => {
            let d = js_sys::Object::new();
            js_sys::Reflect::set(&d, &"code".into(), &pairing.code.as_str().into())?;
            js_sys::Reflect::set(
                &d,
                &"timeout".into(),
                &(pairing.timeout.as_secs() as f64).into(),
            )?;
            ("pairing_code", d.into())
        }
        Event::PairSuccess(ps) => {
            let d = js_sys::Object::new();
            js_sys::Reflect::set(&d, &"id".into(), &ps.id.to_string().into())?;
            js_sys::Reflect::set(&d, &"lid".into(), &ps.lid.to_string().into())?;
            js_sys::Reflect::set(
                &d,
                &"business_name".into(),
                &ps.business_name.as_str().into(),
            )?;
            js_sys::Reflect::set(&d, &"platform".into(), &ps.platform.as_str().into())?;
            ("pair_success", d.into())
        }
        Event::PairError(pe) => {
            let d = js_sys::Object::new();
            js_sys::Reflect::set(&d, &"id".into(), &pe.id.to_string().into())?;
            js_sys::Reflect::set(&d, &"lid".into(), &pe.lid.to_string().into())?;
            js_sys::Reflect::set(
                &d,
                &"business_name".into(),
                &pe.business_name.as_str().into(),
            )?;
            js_sys::Reflect::set(&d, &"platform".into(), &pe.platform.as_str().into())?;
            js_sys::Reflect::set(&d, &"error".into(), &pe.error.as_str().into())?;
            ("pair_error", d.into())
        }
        Event::LoggedOut(lo) => {
            let d = js_sys::Object::new();
            js_sys::Reflect::set(&d, &"on_connect".into(), &lo.on_connect.into())?;
            js_sys::Reflect::set(
                &d,
                &"reason".into(),
                &connect_failure_reason_str(&lo.reason).into(),
            )?;
            ("logged_out", d.into())
        }
        Event::PairingCodeError(error) => {
            let d = js_sys::Object::new();
            if let Some(rejection) = error.rejection {
                js_sys::Reflect::set(&d, &"rejection".into(), &(rejection.code() as f64).into())?;
            }
            if let Some(backoff) = error.backoff {
                js_sys::Reflect::set(&d, &"backoff".into(), &(backoff.as_secs() as f64).into())?;
            }
            js_sys::Reflect::set(&d, &"error".into(), &error.error.as_str().into())?;
            ("pairing_code_error", d.into())
        }
        Event::OwnUsernameUpdate(update) => {
            let data = crate::proto::to_js_value(update)?;
            let info = js_sys::Reflect::get(&data, &interned("info"))?;
            if !info.is_undefined() && !info.is_null() {
                let info = info.unchecked_into::<js_sys::Object>();
                js_sys::Reflect::delete_property(&info, &interned("pin"))?;
            }
            ("own_username_update", data)
        }
        Event::FullHistorySyncOnDemandResponse(response) => {
            let data = crate::proto::to_js_value(response)?;
            if let Some(code) = response.response_code {
                js_sys::Reflect::set(
                    &data,
                    &interned("response_code"),
                    &JsValue::from(code as i32),
                )?;
            }
            ("full_history_sync_on_demand_response", data)
        }
        Event::Notification(node) => {
            let data = node_ref_to_js(node.get())?;
            ("notification", data)
        }
        Event::RawNode(node) => {
            let data = node_ref_to_js(node.get())?;
            ("raw_node", data)
        }
        // Messages and HistorySync never reach this function: the dispatch
        // loop intercepts them and requires the wire-batch callbacks, so they
        // fall through to the unhandled-variant log below if that invariant is
        // ever broken.
        other => {
            log::warn!(
                "unhandled event variant in event_to_js_special: {:?}",
                other
            );
            return Ok(JsValue::UNDEFINED);
        }
    };

    make_js_event(event_type, &data)
}

/// The `pair_success` / `pair_error` payloads cross hand-built, with
/// `Jid::to_string` — the standalone `PairSuccess` / `PairError` declarations
/// and the event union both say `id: string`, and this runs the real
/// conversion over fictitious events so a regression in the producer fails
/// here rather than in a consumer's inbox.
#[cfg(test)]
mod pair_result_boundary_tests {
    use super::{Event, event_to_js};
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test as test;
    use whatsapp_rust::wacore::types::events::{PairError, PairSuccess};
    use whatsapp_rust::wacore_binary::jid::Jid;

    fn envelope_field(event: &JsValue, key: &'static str) -> JsValue {
        js_sys::Reflect::get(event, &JsValue::from_str(key))
            .unwrap_or_else(|_| panic!("pair result envelope has no {key}"))
    }

    fn data_string(data: &JsValue, field: &'static str) -> String {
        let value = js_sys::Reflect::get(data, &JsValue::from_str(field))
            .unwrap_or_else(|_| panic!("pair result data has no {field}"));
        if !value.is_string() {
            panic!("pair result {field} is not a string");
        }
        value
            .as_string()
            .unwrap_or_else(|| panic!("pair result {field} is not a string"))
    }

    fn converted(event: &Event) -> JsValue {
        match event_to_js(event) {
            Ok(js) => js,
            Err(_) => panic!("event_to_js refused a fictitious pair result"),
        }
    }

    #[test]
    fn pair_success_crosses_jids_as_strings() {
        let id = Jid::pn("15551234567");
        let lid = Jid::lid("987654321");
        let js = converted(&Event::PairSuccess(
            PairSuccess::builder()
                .id(id.clone())
                .lid(lid.clone())
                .business_name("Fictitious Store".to_string())
                .platform("test".to_string())
                .build(),
        ));
        let data = envelope_field(&js, "data");
        assert_eq!(data_string(&data, "id"), id.to_string());
        assert_eq!(data_string(&data, "lid"), lid.to_string());
    }

    #[test]
    fn pair_error_crosses_jids_as_strings() {
        let id = Jid::pn("15557654321");
        let lid = Jid::lid("123456789");
        let js = converted(&Event::PairError(
            PairError::builder()
                .id(id.clone())
                .lid(lid.clone())
                .business_name("Fictitious Store".to_string())
                .platform("test".to_string())
                .error("fictitious refusal".to_string())
                .build(),
        ));
        let data = envelope_field(&js, "data");
        assert_eq!(data_string(&data, "id"), id.to_string());
        assert_eq!(data_string(&data, "lid"), lid.to_string());
    }
}

/// Parse `[major, minor, patch]` from a JS value into `(u32, u32, u32)`.
/// Returns `Ok(None)` if the value is null/undefined/missing.
fn parse_optional_version(
    value: Option<&JsValue>,
) -> Result<Option<(u32, u32, u32)>, crate::errors::BridgeError> {
    let Some(v) = value else { return Ok(None) };
    if v.is_null() || v.is_undefined() {
        return Ok(None);
    }
    if !js_sys::Array::is_array(v) {
        return Err(crate::errors::internal(
            "version must be a [major, minor, patch] array",
        ));
    }
    let arr = js_sys::Array::from(v);
    if arr.length() != 3 {
        return Err(crate::errors::internal(
            "version array must have exactly 3 elements [major, minor, patch]",
        ));
    }
    let parse = |i: u32| -> Result<u32, crate::errors::BridgeError> {
        let n = arr
            .get(i)
            .as_f64()
            .ok_or_else(|| crate::errors::internal("version array elements must be numbers"))?;
        if !n.is_finite() || n < 0.0 || n > u32::MAX as f64 || n.fract() != 0.0 {
            return Err(crate::errors::internal(
                "version array elements must be non-negative integers fitting in u32",
            ));
        }
        Ok(n as u32)
    };
    Ok(Some((parse(0)?, parse(1)?, parse(2)?)))
}

/// Parse the optional Noise cert-chain bypass flag. Absent, null, undefined
/// or false keeps strict verification; only an explicit `true` opts the
/// built client into accepting a chain not rooted in WhatsApp's issuer.
/// Missing and null map to `Strict` directly rather than through the core
/// default, which a legacy Cargo feature is allowed to change. Anything
/// else is the caller's own `dangerSkipCertChainVerify` argument, not a
/// default to guess.
fn parse_noise_cert_policy(
    value: Option<&JsValue>,
) -> Result<whatsapp_rust::handshake::NoiseCertPolicy, crate::errors::BridgeError> {
    use whatsapp_rust::handshake::NoiseCertPolicy;
    let Some(v) = value else {
        return Ok(NoiseCertPolicy::Strict);
    };
    if v.is_null() || v.is_undefined() {
        return Ok(NoiseCertPolicy::Strict);
    }
    match v.as_bool() {
        Some(true) => Ok(NoiseCertPolicy::DangerSkipCertChainVerify),
        Some(false) => Ok(NoiseCertPolicy::Strict),
        None => Err(crate::errors::invalid_arg(
            "dangerSkipCertChainVerify",
            "dangerSkipCertChainVerify must be a boolean",
        )),
    }
}

/// `None` when the host leaves the policy to the core's default.
fn parse_presence_policy(
    policies: Option<&JsValue>,
) -> Result<Option<whatsapp_rust::PresencePolicy>, crate::errors::BridgeError> {
    use whatsapp_rust::PresencePolicy;
    let Some(policies) = policies.filter(|value| !value.is_null() && !value.is_undefined()) else {
        return Ok(None);
    };
    let invalid = || {
        crate::errors::invalid_arg(
            "policies",
            "policies.presencePolicy must be \"automatic\" or \"manual\"",
        )
    };
    let value = js_sys::Reflect::get(policies, &"presencePolicy".into()).map_err(|_| invalid())?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    match value.as_string().as_deref() {
        Some("automatic") => Ok(Some(PresencePolicy::Automatic)),
        Some("manual") => Ok(Some(PresencePolicy::Manual)),
        _ => Err(invalid()),
    }
}

/// Parse the optional pre-key upload batch size. The core clamps to the
/// protocol-safe range at upload time, so we only reject inputs that can't be a
/// valid count here (non-numeric / negative / fractional / beyond u32).
fn parse_optional_count(
    value: Option<&JsValue>,
) -> Result<Option<usize>, crate::errors::BridgeError> {
    let Some(v) = value else { return Ok(None) };
    if v.is_null() || v.is_undefined() {
        return Ok(None);
    }
    let n = v
        .as_f64()
        .ok_or_else(|| crate::errors::internal("wantedPreKeyCount must be a number"))?;
    if !n.is_finite() || n < 0.0 || n > u32::MAX as f64 || n.fract() != 0.0 {
        return Err(crate::errors::internal(
            "wantedPreKeyCount must be a non-negative integer fitting in u32",
        ));
    }
    Ok(Some(n as usize))
}

/// Whether `value` is a millisecond count that survives the cast to `u64`.
///
/// The upper bound is not pedantry: `as u64` saturates, so a caller asking for
/// `2 ** 64` ms would otherwise get `u64::MAX` — around 584 million years —
/// instead of an error.
fn is_representable_millis(value: f64) -> bool {
    value.is_finite() && value >= 0.0 && value < u64::MAX as f64
}

const MILLIS_RANGE: &str = "must be a non-negative number of milliseconds below 2^64";

fn parse_optional_timeout_ms(
    field: &'static str,
    value: Option<f64>,
) -> Result<Option<std::time::Duration>, crate::errors::BridgeError> {
    match value {
        Some(value) if is_representable_millis(value) => {
            Ok(Some(std::time::Duration::from_millis(value as u64)))
        }
        Some(_) => Err(crate::errors::BridgeError::InvalidArgument {
            field: field.into(),
            reason: MILLIS_RANGE.into(),
        }),
        None => Ok(None),
    }
}

/// Same validation as [`parse_optional_timeout_ms`], for the calls where the
/// core takes a timeout rather than an option and there is no default to fall
/// back to.
fn parse_timeout_ms(
    field: &'static str,
    value: f64,
) -> Result<std::time::Duration, crate::errors::BridgeError> {
    if is_representable_millis(value) {
        Ok(std::time::Duration::from_millis(value as u64))
    } else {
        Err(crate::errors::BridgeError::InvalidArgument {
            field: field.into(),
            reason: MILLIS_RANGE.into(),
        })
    }
}

const TIMESTAMP_RANGE: &str = "must be a finite number of milliseconds inside the i64 range";

/// A millisecond instant the core takes as `i64`.
///
/// Not [`parse_timeout_ms`]: that is a duration, so it is unsigned and its own
/// range check applies. This is a point in time, and which instants are
/// meaningful is the core's rule to enforce — `mute_chat_until` already
/// rejects anything at or before the epoch. What the core cannot catch is the
/// cast: `as i64` saturates, so `Infinity` arrives as `i64::MAX` and passes
/// every check downstream of it.
fn parse_timestamp_ms(field: &'static str, value: f64) -> Result<i64, crate::errors::BridgeError> {
    // `i64::MIN as f64` and `i64::MAX as f64` are both exactly ±2^63, so the
    // upper comparison has to be strict where the lower one does not.
    if value.is_finite() && value >= i64::MIN as f64 && value < i64::MAX as f64 {
        Ok(value as i64)
    } else {
        Err(crate::errors::BridgeError::InvalidArgument {
            field: field.into(),
            reason: TIMESTAMP_RANGE.into(),
        })
    }
}

// ---------------------------------------------------------------------------
// Initialization
// ---------------------------------------------------------------------------

/// Initialize the WASM environment. Must be called once before creating clients
/// or using provider-routed AES-GCM exports.
///
/// Accepts an optional JS logger (pino-compatible) to route all Rust logs through.
/// If no logger is provided, falls back to console.log with "warn" level.
#[wasm_bindgen(js_name = initWasmEngine, skip_typescript)]
pub fn init_wasm_engine(logger: JsValue, crypto: JsValue) {
    console_error_panic_hook::set_once();

    #[cfg(feature = "memory-profiling")]
    if let Err(error) = crate::memory_profile::install_trace_profiler() {
        // Initialization is intentionally idempotent from JS. A second call
        // finds the same process-wide subscriber already installed.
        log::debug!("WASM allocation tracing subscriber already set: {error}");
    }

    if !logger.is_undefined() && !logger.is_null() {
        // Use the JS logger adapter — all Rust log::* calls go through pino
        let js_logger: crate::logger::JsLogger = logger.unchecked_into();
        let _ = crate::logger::set_logger(js_logger);
    } else {
        // No logger provided — fall back to console.log
        let _ = console_log::init_with_level(log::Level::Warn);
    }

    js_time::init_time_provider();

    if let Err(e) = crate::js_crypto::try_install_from_js(&crypto) {
        log::warn!("skipping native crypto provider: {e:?}");
    }

    crate::crypto::mark_engine_initialized();
}

// ---------------------------------------------------------------------------
// Client creation
// ---------------------------------------------------------------------------

/// A full WhatsApp client running in WASM.
///
/// Usage from JS:
/// ```js
/// initWasmEngine();
/// const client = await createWhatsAppClient(transportConfig, httpConfig, onEvent);
/// // Resolution is the initialization barrier: persistence, adapters and the
/// // core client are ready. It does not mean connected, authenticated, or run.
/// await client.run();
/// ```
///
/// The returned promise resolves only after constructor-originated asynchronous
/// initialization completes. It rejects with the original structured error and
/// is not a connection or history-sync readiness signal; use `connect()`,
/// `waitForConnected()`, or events for those states. This preserves the
/// existing factory shape while making its completion contract explicit.
#[wasm_bindgen(js_name = createWhatsAppClient, skip_typescript)]
// Nine positional arguments is the reviewed JS contract: wasm-bindgen
// exports cannot take a builder, so the arity grows with the surface.
#[allow(clippy::too_many_arguments)]
pub async fn create_whatsapp_client(
    transport_config: JsValue,
    http_config: JsValue,
    on_event: Option<JsValue>,
    store: Option<JsValue>,
    cache_config_js: Option<JsValue>,
    version_js: Option<JsValue>,
    wanted_pre_key_count_js: Option<JsValue>,
    noise_cert_policy_js: Option<JsValue>,
    policies_js: Option<JsValue>,
) -> Result<WasmWhatsAppClient, crate::errors::BridgeError> {
    let policies = parse_client_policies(noise_cert_policy_js.as_ref(), policies_js.as_ref())?;
    let backend: Arc<dyn wacore::store::traits::Backend> = match store {
        Some(ref store_val) if !store_val.is_null() && !store_val.is_undefined() => {
            js_backend::new_js_backend(js_backend::JsBackendHandles::from_js(store_val)?)
        }
        _ => {
            info!("Using in-memory storage (no persistence)");
            js_backend::new_in_memory_backend()
        }
    };
    create_client_with_backend(
        transport_config,
        http_config,
        on_event,
        backend,
        None,
        cache_config_js,
        version_js,
        wanted_pre_key_count_js,
        policies,
    )
    .await
}

/// Same construction as `createWhatsAppClient`, except the backend is
/// the socket-owned native store carried by `native_store_owner`
/// instead of a JS store or a fresh ephemeral backend. The owner is
/// claimed for exactly this client's lifetime; claiming an owner a
/// live client already holds is a construction error.
#[wasm_bindgen(js_name = createWhatsAppClientWithNativeStore, skip_typescript, unchecked_return_type = "Promise<WasmWhatsAppClient>")]
#[allow(clippy::too_many_arguments)]
pub fn create_whatsapp_client_with_native_store(
    native_store_owner: &NativeStoreOwner,
    transport_config: JsValue,
    http_config: JsValue,
    on_event: Option<JsValue>,
    cache_config_js: Option<JsValue>,
    version_js: Option<JsValue>,
    wanted_pre_key_count_js: Option<JsValue>,
    noise_cert_policy_js: Option<JsValue>,
    policies_js: Option<JsValue>,
) -> js_sys::Promise {
    // Claim synchronously, before any await: the guard moves into the
    // future and into the client, so a failure anywhere below releases
    // it on drop. The borrowed owner handle itself never crosses an
    // await point.
    let claimed = native_store_owner.claim();
    wasm_bindgen_futures::future_to_promise(async move {
        let (backend, guard) = claimed.map_err(JsValue::from)?;
        let policies = parse_client_policies(noise_cert_policy_js.as_ref(), policies_js.as_ref())
            .map_err(JsValue::from)?;
        create_client_with_backend(
            transport_config,
            http_config,
            on_event,
            backend,
            Some(guard),
            cache_config_js,
            version_js,
            wanted_pre_key_count_js,
            policies,
        )
        .await
        .map(JsValue::from)
        .map_err(JsValue::from)
    })
}

struct ParsedClientPolicies {
    noise_cert_policy: whatsapp_rust::handshake::NoiseCertPolicy,
    history_sync_admission: Option<crate::history_sync_admission::JsHistorySyncAdmission>,
    additional_static_media_hosts: Vec<whatsapp_rust::wacore::download::MediaHost>,
    presence_policy: Option<whatsapp_rust::PresencePolicy>,
}

fn parse_client_policies(
    noise_cert_policy_js: Option<&JsValue>,
    policies_js: Option<&JsValue>,
) -> Result<ParsedClientPolicies, crate::errors::BridgeError> {
    Ok(ParsedClientPolicies {
        noise_cert_policy: parse_noise_cert_policy(noise_cert_policy_js)?,
        history_sync_admission:
            crate::history_sync_admission::JsHistorySyncAdmission::from_policies(policies_js)?,
        additional_static_media_hosts: crate::history_sync_admission::static_media_hosts(
            policies_js,
        )?,
        presence_policy: parse_presence_policy(policies_js)?,
    })
}

#[allow(clippy::too_many_arguments)]
async fn create_client_with_backend(
    transport_config: JsValue,
    http_config: JsValue,
    on_event: Option<JsValue>,
    backend: Arc<dyn wacore::store::traits::Backend>,
    native_store_owner: Option<NativeStoreOwnerClaim>,
    cache_config_js: Option<JsValue>,
    version_js: Option<JsValue>,
    wanted_pre_key_count_js: Option<JsValue>,
    policies: ParsedClientPolicies,
) -> Result<WasmWhatsAppClient, crate::errors::BridgeError> {
    let ParsedClientPolicies {
        noise_cert_policy,
        history_sync_admission,
        additional_static_media_hosts,
        presence_policy,
    } = policies;
    // The core owns runtime ports through Arc even on the local WASM executor.
    #[allow(clippy::arc_with_non_send_sync)]
    let base_runtime = Arc::new(wacore::runtime::CryptoRuntime::new(
        Arc::new(WasmRuntime),
        crate::js_crypto::default_provider(),
    )) as Arc<dyn wacore::runtime::Runtime>;
    #[cfg(feature = "memory-profiling")]
    let (runtime, alloc_meter): (
        Arc<dyn wacore::runtime::Runtime>,
        Option<Arc<wacore::stats::AllocMeter>>,
    ) = {
        let meter = Arc::new(wacore::stats::AllocMeter::new());
        let instrument = Arc::new(crate::memory_profile::CoreTaskInstrument::new(
            meter.clone(),
        )) as Arc<dyn wacore::stats::TaskInstrument>;
        // The core runtime contract requires Arc even for local WASM executors.
        #[allow(clippy::arc_with_non_send_sync)]
        let metered_runtime = Arc::new(wacore::stats::InstrumentedRuntime::new(
            base_runtime,
            instrument,
        )) as Arc<dyn wacore::runtime::Runtime>;
        // The decorator crosses the same Arc<dyn Runtime> core boundary.
        #[allow(clippy::arc_with_non_send_sync)]
        let runtime = Arc::new(crate::memory_profile::TraceContextRuntime::new(
            metered_runtime,
        ));
        (runtime, Some(meter))
    };
    #[cfg(not(feature = "memory-profiling"))]
    let (runtime, alloc_meter): (
        Arc<dyn wacore::runtime::Runtime>,
        Option<Arc<wacore::stats::AllocMeter>>,
    ) = (base_runtime, None);
    let transport_factory = JsTransportFactory::from_js(transport_config)?;
    let transport_callback_state = transport_factory.callback_state();
    let transport_factory = Arc::new(transport_factory) as Arc<dyn wacore::net::TransportFactory>;
    let http_client =
        Arc::new(JsHttpClientAdapter::from_js(http_config)?) as Arc<dyn wacore::net::HttpClient>;

    let persistence_manager: Arc<whatsapp_rust::store::persistence_manager::PersistenceManager> =
        Arc::new(
            whatsapp_rust::store::persistence_manager::PersistenceManager::new(backend.clone())
                .await
                // A corrupt record or a failing host callback is a storage
                // failure, not a bridge bug: walk the typed chain so it keeps
                // its kind instead of collapsing into `internal`.
                .map_err(|e| crate::errors::BridgeError::from_error_chain(&e))?,
        );

    let cache_config = build_cache_config(cache_config_js.as_ref())?;
    let override_version = parse_optional_version(version_js.as_ref())?;
    let wanted_pre_key_count = parse_optional_count(wanted_pre_key_count_js.as_ref())?;

    let mut options = whatsapp_rust::client::ClientOptions::default();
    options.additional_static_media_hosts = additional_static_media_hosts;
    let builder = whatsapp_rust::client::ClientBuilder::new()
        .with_options(options)
        .with_runtime_arc(runtime.clone())
        .with_persistence_manager(persistence_manager.clone())
        .with_transport_factory_arc(transport_factory)
        .with_http_client_arc(http_client)
        .with_cache_config(cache_config)
        .with_noise_cert_policy(noise_cert_policy);
    let builder = if let Some(admission) = history_sync_admission {
        builder.with_history_sync_admission(admission)
    } else {
        builder
    };
    let builder = match override_version {
        Some(version) => builder.with_version_override(version),
        None => builder,
    };
    let builder = match presence_policy {
        Some(policy) => builder.with_presence_policy(policy),
        None => builder,
    };
    let (client, sync_rx) = builder
        .build()
        .await
        .map(|build| build.into_parts())
        .map_err(|e| crate::errors::internal(e.to_string()))?;

    // Apply before connecting so it takes effect on the first pre-key upload;
    // smaller batches matter for the WASM/embedded heap (default is 812).
    if let Some(count) = wanted_pre_key_count {
        client.set_wanted_pre_key_count(count);
    }

    // Start the periodic saver AFTER the Client exists so we can subscribe to
    // its shutdown signal. The returned `AbortHandle` is stored on the wrapper
    // and also aborted explicitly in `disconnect()` — belt-and-suspenders with
    // the self-terminating shutdown arm in the saver loop.
    let saver_handle = persistence_manager.clone().run_background_saver(
        runtime.clone(),
        std::time::Duration::from_secs(5),
        client.shutdown_signal(),
    );

    let event_subscription = if let Some(callback) = on_event {
        let callbacks = JsEventCallbacks::from_js(callback)?;
        let handler = Arc::new(JsEventHandler::new(callbacks)) as Arc<dyn EventHandler>;
        Some(client.subscribe_handler(handler))
    } else {
        None
    };

    Ok(WasmWhatsAppClient {
        client: CoreClient::new(client),
        transport_callback_state,
        runtime,
        run_observation: Arc::new(Mutex::new(RunObservation::default())),
        sync_rx: Some(sync_rx),
        saver_handle: Rc::new(RefCell::new(Some(saver_handle))),
        run_handle: Rc::new(RefCell::new(None)),
        connection_handle: Rc::new(RefCell::new(None)),
        connection_reader_done: Rc::new(RefCell::new(None)),
        connection_established: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        sync_worker_handle: Rc::new(RefCell::new(None)),
        _event_subscription: event_subscription,
        raw_node_lease: Mutex::new(None),
        teardown_gate: Arc::new(TeardownGate::new()),
        teardown_kind: Arc::new(std::sync::atomic::AtomicU8::new(0)),
        alloc_meter,
        native_store_owner,
    })
}

#[cfg(test)]
mod native_store_owner_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn claim_blocks_second_live_claim_and_release_allows_next_generation() {
        let owner = NativeStoreOwner::new();
        let (backend, guard) = owner.claim().unwrap();
        assert!(Arc::ptr_eq(&backend, &owner.inner.backend));
        // The blocked claim names the sibling factory's own parameter,
        // never the original factory's `store` argument.
        match owner.claim() {
            Err(crate::errors::BridgeError::InvalidArgument { field, reason }) => {
                assert_eq!(field, "nativeStoreOwner");
                assert!(reason.contains("already backs a live client"), "{reason}");
            }
            Err(_) => panic!("expected invalid-argument claim rejection"),
            Ok(_) => panic!("expected claim to be rejected while held"),
        }
        // Dropping the guard without a client (a construction that
        // failed after claiming) releases the claim for the next try.
        drop(guard);
        let (backend2, _guard2) = owner.claim().unwrap();
        assert!(Arc::ptr_eq(&backend2, &owner.inner.backend));
    }

    #[test]
    fn cloned_guard_keeps_claim_after_wrapper_guard_drops() {
        let owner = NativeStoreOwner::new();
        let (_backend, guard) = owner.claim().unwrap();
        // An admitted teardown future holds this clone after the
        // wrapper's own guard is gone.
        let future_guard = guard.clone();
        drop(guard);
        assert!(owner.claim().is_err());
        drop(future_guard);
        assert!(owner.claim().is_ok());
    }

    #[test]
    fn reader_done_guard_releases_claim_before_signalling() {
        let owner = NativeStoreOwner::new();
        let (_backend, guard) = owner.claim().unwrap();
        let (tx, rx) = async_channel::bounded(1);
        let done_guard = ReaderDoneGuard {
            claim: Some(guard),
            done: tx,
        };
        drop(done_guard);
        // The signal lands only after the claim clone is gone, so a
        // teardown future joining it may reclaim immediately after.
        assert!(rx.try_recv().is_ok());
        assert!(owner.claim().is_ok());
    }

    #[test]
    async fn admitted_disconnect_future_retains_claim_until_it_settles() {
        // The flush gate lives in the JS store callbacks the barrier
        // fixture already proves run during disconnect on an idle
        // client. All signals are local closures on the store object:
        // `arm()` gates later flushes, `entered()` resolves when the
        // gated flush is entered, `release()` opens the gate. Arming
        // after creation keeps fixture setup flushes from hanging.
        let store = js_sys::eval(
            "(() => { let armed = false; let releaseFlush = null; let signalEntered = null; const entered = new Promise(r => { signalEntered = r; }); const gate = new Promise(r => { releaseFlush = r; }); return { get: async () => null, set: async () => {}, delete: async () => {}, commitPatch: async () => {}, commitSnapshot: async () => {}, touchTcTokenSenderTimestamp: async () => {}, storeReceivedTcToken: async () => {}, flush: async () => { if (armed) { signalEntered(); await gate; } }, arm() { armed = true; }, entered: () => entered, release: () => releaseFlush() }; })()",
        )
        .unwrap();
        let transport = js_sys::eval("({connect(){},send(){},disconnect(){}})").unwrap();
        let http =
            js_sys::eval("({execute:async()=>{throw new Error('unexpected HTTP')}})").unwrap();
        let store_for_client = store.clone();
        let mut client = create_whatsapp_client(
            transport,
            http,
            None,
            Some(store_for_client),
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        let owner = NativeStoreOwner::new();
        let (_backend, guard) = owner.claim().unwrap();
        client.native_store_owner = Some(guard);

        let arm: js_sys::Function = js_sys::Reflect::get(&store, &"arm".into())
            .unwrap()
            .dyn_into()
            .unwrap();
        arm.call0(&store).unwrap();

        let disconnecting = client.disconnect();
        // Deadline only turns a never-entered gate into a clear failure;
        // the entered promise itself is the deterministic checkpoint.
        let entered_promise: js_sys::Promise = js_sys::Reflect::get(&store, &"entered".into())
            .unwrap()
            .dyn_into::<js_sys::Function>()
            .unwrap()
            .call0(&store)
            .unwrap()
            .dyn_into()
            .unwrap();
        let timeout_handle = js_sys::eval(
            "(() => { let id; const promise = new Promise(r => { id = setTimeout(() => r('timeout'), 5000); }); return { promise, cancel: () => clearTimeout(id) }; })()",
        )
        .unwrap();
        let timeout_promise: js_sys::Promise =
            js_sys::Reflect::get(&timeout_handle, &"promise".into())
                .unwrap()
                .dyn_into()
                .unwrap();
        let entered = futures::future::select(
            Box::pin(wasm_bindgen_futures::JsFuture::from(entered_promise)),
            Box::pin(wasm_bindgen_futures::JsFuture::from(timeout_promise)),
        )
        .await;
        if matches!(entered, futures::future::Either::Left(_)) {
            // Entry won the race: cancel the deadline so no timer is
            // left pending behind the settled test.
            let cancel: js_sys::Function = js_sys::Reflect::get(&timeout_handle, &"cancel".into())
                .unwrap()
                .dyn_into()
                .unwrap();
            cancel.call0(&timeout_handle).unwrap();
        }
        let release = || {
            let release_fn: js_sys::Function = js_sys::Reflect::get(&store, &"release".into())
                .unwrap()
                .dyn_into()
                .unwrap();
            release_fn.call0(&store).unwrap();
        };
        if matches!(entered, futures::future::Either::Right(_)) {
            // Cleanup before failing: open the gate and let the admitted
            // teardown settle so nothing is left hanging.
            release();
            let _ = wasm_bindgen_futures::JsFuture::from(disconnecting).await;
            panic!("disconnect teardown never reached the gated flush");
        }

        // The wrapper is gone, but the admitted future cloned the guard:
        // a second claim must still be rejected, naming this factory's
        // own parameter. Removing that capture makes this succeed and
        // fails the test.
        drop(client);
        let blocked = owner.claim();
        release();
        wasm_bindgen_futures::JsFuture::from(disconnecting)
            .await
            .expect("admitted disconnect should settle after the flush gate opens");
        match blocked {
            Err(crate::errors::BridgeError::InvalidArgument { field, .. }) => {
                assert_eq!(field, "nativeStoreOwner");
            }
            Err(_) => panic!("expected invalid-argument claim rejection"),
            Ok(_) => panic!("expected claim to be retained by the pending teardown"),
        }
        assert!(owner.claim().is_ok());
    }

    #[test]
    fn owners_are_isolated() {
        let a = NativeStoreOwner::new();
        let b = NativeStoreOwner::new();
        let (backend_a, _guard_a) = a.claim().unwrap();
        let (backend_b, _guard_b) = b.claim().unwrap();
        assert!(!Arc::ptr_eq(&backend_a, &backend_b));
    }

    #[test]
    fn terminal_drop_releases_the_backend() {
        let weak;
        {
            let owner = NativeStoreOwner::new();
            let (_backend, guard) = owner.claim().unwrap();
            weak = Arc::downgrade(&owner.inner);
            drop(guard);
            drop(owner);
        }
        assert!(weak.upgrade().is_none());
    }
}

#[cfg(test)]
mod presence_policy_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;
    use whatsapp_rust::PresencePolicy;

    async fn policy_of(policies: Option<&str>) -> PresencePolicy {
        let transport = js_sys::eval("({connect(){},send(){},disconnect(){}})").unwrap();
        let http =
            js_sys::eval("({execute:async()=>{throw new Error('unexpected HTTP')}})").unwrap();
        let policies = policies.map(|source| js_sys::eval(source).unwrap());
        let client = create_whatsapp_client(
            transport, http, None, None, None, None, None, None, policies,
        )
        .await
        .unwrap();
        let core = client.client.unwaited(Unwaited::Local);
        let policy = core.presence_policy();
        core.signal_shutdown_sync();
        policy
    }

    #[test]
    async fn the_configured_policy_reaches_the_core() {
        assert_eq!(
            policy_of(Some("({presencePolicy:'manual'})")).await,
            PresencePolicy::Manual
        );
        assert_eq!(
            policy_of(Some("({presencePolicy:'automatic'})")).await,
            PresencePolicy::Automatic
        );
    }

    #[test]
    async fn an_absent_policy_keeps_the_core_default() {
        let default = whatsapp_rust::client::ClientOptions::default().presence_policy;
        assert_eq!(policy_of(None).await, default);
        assert_eq!(policy_of(Some("({})")).await, default);
    }
}

#[cfg(all(test, feature = "client-media"))]
mod static_media_policy_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    async fn client(policies: Option<JsValue>, http: JsValue) -> WasmWhatsAppClient {
        let transport = js_sys::eval("({connect(){},send(){},disconnect(){}})").unwrap();
        create_whatsapp_client(
            transport, http, None, None, None, None, None, None, policies,
        )
        .await
        .unwrap()
    }

    /// Exercise origin checks through actual constructed clients and HTTP callbacks.
    #[test]
    async fn configured_static_hosts_are_exact_copied_and_per_client() {
        // The HTTP adapter calls with a null receiver, so capture state in a closure.
        let http = js_sys::eval("(() => {const calls=[];return {calls,execute:async url=>{calls.push(url);return {statusCode:302,body:new Uint8Array()}}}})()").unwrap();
        let policies = js_sys::eval("({additionalStaticMediaHosts:['cdn.example:8443']})").unwrap();
        let strict = client(None, http.clone()).await;
        let configured = client(Some(policies.clone()), http.clone()).await;
        let original =
            js_sys::Reflect::get(&policies, &"additionalStaticMediaHosts".into()).unwrap();
        js_sys::Reflect::set(&original, &0.into(), &"elsewhere.example".into()).unwrap();
        let calls: js_sys::Array = js_sys::Reflect::get(&http, &"calls".into())
            .unwrap()
            .unchecked_into();
        let mut image = whatsapp_rust::waproto::whatsapp::message::ImageMessage::default();
        image.static_url = Some("https://cdn.example:8443/fixture".into());
        image.media_key = Some(vec![0; 32]);
        image.file_sha256 = Some(vec![0; 32]);
        image.file_enc_sha256 = Some(vec![0; 32]);
        let limits = whatsapp_rust::download::DownloadLimits::default();
        assert!(
            strict
                .client
                .unwaited(Unwaited::Local)
                .download(&image, limits)
                .await
                .is_err()
        );
        assert_eq!(calls.length(), 0);
        assert!(
            configured
                .client
                .unwaited(Unwaited::Local)
                .download(&image, limits)
                .await
                .is_err()
        );
        assert_eq!(
            calls.length(),
            1,
            "the authorized origin must reach HTTP; 302 must not be followed"
        );
        for url in [
            "https://cdn.example:8444/fixture",
            "http://cdn.example:8443/fixture",
            "https://cdn.example.evil:8443/fixture",
            "https://elsewhere.example/fixture",
        ] {
            image.static_url = Some(url.into());
            assert!(
                configured
                    .client
                    .unwaited(Unwaited::Local)
                    .download(&image, limits)
                    .await
                    .is_err()
            );
            assert_eq!(calls.length(), 1, "untrusted origin reached HTTP");
        }
        strict
            .client
            .unwaited(Unwaited::Local)
            .signal_shutdown_sync();
        configured
            .client
            .unwaited(Unwaited::Local)
            .signal_shutdown_sync();
    }
}

// ---------------------------------------------------------------------------
// Client wrapper
// ---------------------------------------------------------------------------

/// Home of [`CoreClient`], and the only place its inner client is nameable.
///
/// The domain modules are siblings of this one rather than descendants, so the
/// field below is out of their reach: `self.client.0` does not compile from
/// `wasm_client/*.rs`, and `online()` or `unwaited(…)` is the only way in.
mod core_client {
    use super::Arc;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::sync::Mutex;

    /// Why a call reaches the core without waiting for a reconnect in flight.
    ///
    /// A `#[wasm_bindgen]` method cannot get at the client without saying one of
    /// these or asking for [`CoreClient::online`], which is what keeps the next
    /// method added here from landing in a bucket nobody chose for it. The value is
    /// never read: it exists so the choice is written down where the call is, and
    /// so the set below can be found by name rather than kept in a list somewhere
    /// else that would drift.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Unwaited {
        /// Nothing crosses the wire, so there is no connection to wait for.
        Local,
        /// The core discards this on a lost connection rather than retrying it. A
        /// receipt, an ack or a presence held back until the next socket says
        /// something about a moment that has passed.
        ConnectionBound,
        /// The socket itself is the subject — establishing one, driving one, or
        /// reporting on one.
        ThisSocket,
        /// The operation re-drives itself, or is built so its caller can re-issue
        /// it. Waiting would sit in front of a retry that already exists.
        Redriven,
        /// An opaque node from the caller. The bridge cannot tell an IQ that
        /// survives a reconnect from an ack that does not, so it does not guess;
        /// `reachability()` and `waitUntilReachable()` put the choice with the
        /// caller, who knows what the node is.
        Opaque,
        /// The method returns before anything is sent, so there is no call to hold.
        /// Whatever it hands back reports its own failure.
        Deferred,
        /// The socket is needed only when a cache the bridge cannot see is
        /// cold, and the core decides that per call. Holding it would park an
        /// HTTP transfer that a warm cache serves with no socket at all.
        Cached,
    }

    /// The core client, reachable only by saying what this call is.
    ///
    /// [`online`](Self::online) holds the call while a reconnect is in flight;
    /// [`unwaited`](Self::unwaited) does not, and names why. There is no third way
    /// in and no plain field, so a method added later has to pick one.
    #[derive(Clone)]
    pub(crate) struct CoreClient {
        client: Arc<whatsapp_rust::Client>,
        parked: Arc<Parked>,
        operation_cancel: async_channel::Sender<()>,
        operation_cancelled: async_channel::Receiver<()>,
        scheduled_prepared: Rc<RefCell<BTreeMap<String, StoredPreparedScheduled>>>,
        scheduled_reserved: Rc<Cell<usize>>,
    }

    /// A sealed schedule retained between `prepareScheduledMessage` and
    /// `publishScheduledMessage`, keyed by its reveal key ID.
    ///
    /// Field order is the safety argument: `prepared` drops before the
    /// `Arc` it borrows through, never after.
    pub(crate) struct StoredPreparedScheduled {
        prepared: whatsapp_rust::PreparedScheduledMessage<'static>,
        #[allow(dead_code)]
        client: Arc<whatsapp_rust::Client>,
        #[allow(dead_code)]
        reservation: ScheduledReservation,
    }

    impl StoredPreparedScheduled {
        pub(crate) fn prepared_mut(
            &mut self,
        ) -> &mut whatsapp_rust::PreparedScheduledMessage<'static> {
            &mut self.prepared
        }
    }

    /// How many sealed schedules one client may hold unpublished. Past this
    /// a new prepare is refused instead of retaining more envelopes (and
    /// their reveal keys) than a caller can still need. The count includes
    /// schedules taken out for a publish still in flight: each entry owns a
    /// [`ScheduledReservation`] from retain until it is dropped, so taking
    /// an entry out of the map never frees its slot early, and restoring it
    /// after a failed publish never double-counts it.
    const MAX_RETAINED_SCHEDULED_PREPARED: usize = 64;

    /// One reserved slot in the retained-schedule cap. Dropping it releases
    /// the slot, on publish completion, on discard, and when a publish
    /// future is dropped mid-flight alike.
    pub(crate) struct ScheduledReservation {
        reserved: Rc<Cell<usize>>,
    }

    impl ScheduledReservation {
        fn new(reserved: Rc<Cell<usize>>) -> Self {
            reserved.set(reserved.get() + 1);
            Self { reserved }
        }
    }

    impl Drop for ScheduledReservation {
        fn drop(&mut self) {
            self.reserved.set(self.reserved.get().saturating_sub(1));
        }
    }

    fn scheduled_capacity_available(reserved: &Cell<usize>) -> bool {
        reserved.get() < MAX_RETAINED_SCHEDULED_PREPARED
    }

    /// The calls waiting at the gate, and the only way to let them go.
    ///
    /// A parked call leaves a sender here and holds the other end; dropping the
    /// sender is what wakes it. Entries are keyed so a call that leaves on its
    /// own takes its own with it.
    #[derive(Default)]
    struct Parked {
        state: Mutex<ParkedState>,
    }

    #[derive(Default)]
    struct ParkedState {
        next: u64,
        waiting: BTreeMap<u64, async_channel::Sender<()>>,
    }

    impl Parked {
        fn enrol(&self) -> (u64, async_channel::Receiver<()>) {
            let (tx, rx) = async_channel::bounded(1);
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let id = state.next;
            state.next += 1;
            state.waiting.insert(id, tx);
            (id, rx)
        }

        /// Leaves the waiting set, and says whether this call was still in it.
        /// `release_all` takes what it counts, so a `false` is the same fact as
        /// having been counted.
        fn leave(&self, id: u64) -> bool {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .waiting
                .remove(&id)
                .is_some()
        }

        fn release_all(&self) -> u32 {
            let released = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                core::mem::take(&mut state.waiting)
            };
            let count = released.len() as u32;
            drop(released);
            count
        }
    }

    /// Takes a call out of the waiting set however its park ends.
    struct LeaveOnDrop<'a> {
        parked: &'a Parked,
        id: u64,
    }

    impl LeaveOnDrop<'_> {
        fn leave(&self) -> bool {
            self.parked.leave(self.id)
        }
    }

    impl Drop for LeaveOnDrop<'_> {
        fn drop(&mut self) {
            self.parked.leave(self.id);
        }
    }

    impl CoreClient {
        pub(crate) fn new(client: Arc<whatsapp_rust::Client>) -> Self {
            let (operation_cancel, operation_cancelled) = async_channel::bounded(1);
            Self {
                client,
                parked: Arc::new(Parked::default()),
                operation_cancel,
                operation_cancelled,
                scheduled_prepared: Rc::new(RefCell::new(BTreeMap::new())),
                scheduled_reserved: Rc::new(Cell::new(0)),
            }
        }

        /// Retain a sealed schedule for a later publish under its reveal key
        /// ID. `client` must be the `Arc` the prepared schedule borrows
        /// through: the entry clones and owns that Arc, which keeps the
        /// allocation alive for as long as the prepared schedule exists.
        /// Taking the Arc by reference is what lets the caller hand over a
        /// schedule still borrowing it.
        pub(crate) fn retain_scheduled_prepared(
            &self,
            key: String,
            client: &Arc<whatsapp_rust::Client>,
            prepared: whatsapp_rust::PreparedScheduledMessage<'_>,
        ) -> Result<(), crate::errors::BridgeError> {
            // SAFETY: `prepared` borrows the `Client` inside the `client`
            // Arc passed alongside it. That allocation outlives every use of
            // the prepared schedule because the stored entry owns a clone
            // of the Arc and drops the prepared schedule first (see
            // `StoredPreparedScheduled`).
            let prepared: whatsapp_rust::PreparedScheduledMessage<'static> =
                unsafe { std::mem::transmute(prepared) };
            let client = client.clone();
            let mut retained = self.scheduled_prepared.borrow_mut();
            if !scheduled_capacity_available(&self.scheduled_reserved)
                && !retained.contains_key(&key)
            {
                return Err(crate::errors::invalid_arg(
                    "revealKeyId",
                    "too many prepared scheduled messages are retained on this client; publish one before preparing another",
                ));
            }
            let reservation = ScheduledReservation::new(self.scheduled_reserved.clone());
            retained.insert(
                key,
                StoredPreparedScheduled {
                    prepared,
                    client,
                    reservation,
                },
            );
            Ok(())
        }

        pub(crate) fn take_scheduled_prepared(&self, key: &str) -> Option<StoredPreparedScheduled> {
            self.scheduled_prepared.borrow_mut().remove(key)
        }

        pub(crate) fn discard_scheduled_prepared(&self, key: &str) -> bool {
            self.take_scheduled_prepared(key).is_some()
        }

        /// Put a taken schedule back after a failed publish attempt. No cap
        /// check and no recount: the entry kept its reservation while it was
        /// taken out, so restoring it cannot push the count past the cap.
        pub(crate) fn restore_scheduled_prepared(
            &self,
            key: String,
            stored: StoredPreparedScheduled,
        ) {
            self.scheduled_prepared.borrow_mut().insert(key, stored);
        }
    }

    impl CoreClient {
        pub(crate) fn operation_cancellation(&self) -> async_channel::Receiver<()> {
            self.operation_cancelled.clone()
        }

        pub(crate) fn cancel_operations(&self) {
            self.operation_cancel.close();
            self.parked.release_all();
        }
    }

    impl CoreClient {
        /// The client, once any reconnect in flight has landed.
        ///
        /// Only `Reconnecting` is waited out — the one state the core says
        /// comes back with nothing further from the caller. Every other
        /// answer falls straight through to the core, which reports what it always
        /// reported: a finished client fails now, a paused one fails now, and a
        /// client nothing is reading fails now. Waiting restores the ability to
        /// ask, never the request that was refused, so nothing is re-sent here.
        ///
        /// Connected, this is a few relaxed loads and a branch. Nothing is
        /// allocated, no boundary is crossed, and the future that does the waiting
        /// is built only once one is needed.
        ///
        /// The error is the caller's own doing: it arrives only after
        /// [`withdraw_parked`](Self::withdraw_parked), and it means the call
        /// stopped here rather than reaching the core.
        #[inline]
        pub(crate) async fn online(
            &self,
        ) -> Result<&Arc<whatsapp_rust::Client>, crate::errors::BridgeError> {
            if self.client.reachability().recovers_on_its_own() {
                self.park().await?;
            }
            Ok(&self.client)
        }

        /// The client as it is right now.
        #[inline]
        pub(crate) fn unwaited(&self, _why: Unwaited) -> &Arc<whatsapp_rust::Client> {
            &self.client
        }

        /// What work handed to the client right now can expect.
        pub(crate) fn reachability(&self) -> crate::result_types::Reachability {
            self.client.reachability().into()
        }

        /// Wait out a reconnect, and report whatever ended the wait.
        pub(crate) async fn wait_until_reachable(&self) -> crate::result_types::Reachability {
            self.client.wait_until_reachable().await.into()
        }

        /// The client, once a reconnect has landed, for a call that has already
        /// had an effect and so cannot be taken back.
        ///
        /// It does not enrol, so `withdraw_parked` neither counts nor releases
        /// it — which is what keeps the count meaning what it says.
        #[inline]
        pub(crate) async fn online_committed(&self) -> &Arc<whatsapp_rust::Client> {
            if self.client.reachability().recovers_on_its_own() {
                self.wait().await;
            }
            &self.client
        }

        /// Let go of every call waiting at the gate right now, and say how many.
        ///
        /// The core delegates cancellation to the caller — drop the future, or
        /// bound it — and a JS caller cannot do either: wasm-bindgen drives an
        /// exported method to completion whether or not its promise is still
        /// held. This is that drop, in the one form that crosses the boundary.
        /// Released calls stop at the gate without reaching the core, and a call
        /// issued afterwards parks like any other.
        pub(crate) fn withdraw_parked(&self) -> u32 {
            self.parked.release_all()
        }

        /// The wait with no way out of it, for [`online_committed`](Self::online_committed).
        #[cold]
        #[inline(never)]
        fn wait(&self) -> std::pin::Pin<Box<dyn core::future::Future<Output = ()> + '_>> {
            Box::pin(async move {
                let _ = self.client.wait_until_reachable().await;
            })
        }

        /// Off the hot path in its own future, so the check above costs one branch
        /// in each of the callers rather than a wait's worth of state machine.
        #[cold]
        #[inline(never)]
        fn park(
            &self,
        ) -> std::pin::Pin<
            Box<dyn core::future::Future<Output = Result<(), crate::errors::BridgeError>> + '_>,
        > {
            Box::pin(async move {
                let (id, withdrawn) = self.parked.enrol();
                let leave = LeaveOnDrop {
                    parked: &self.parked,
                    id,
                };
                let reachable = std::pin::pin!(self.client.wait_until_reachable());
                let withdrawn = std::pin::pin!(withdrawn.recv());
                let ended = futures::future::select(reachable, withdrawn).await;
                // The count is the promise: a call `withdraw_parked` counted is a
                // call that does not reach the core, whichever of the two landed
                // first. Both can be ready before this future is polled again —
                // `withdraw_parked` is synchronous, so it runs between polls by
                // construction — and leaving is what says which happened.
                if !leave.leave() {
                    return Err(crate::errors::BridgeError::Withdrawn);
                }
                match ended {
                    futures::future::Either::Left(_) => Ok(()),
                    futures::future::Either::Right(_) => Err(crate::errors::BridgeError::Withdrawn),
                }
            })
        }
    }

    #[cfg(test)]
    mod scheduled_reservation_tests {
        use super::*;
        use wasm_bindgen_test::wasm_bindgen_test as test;

        /// Bookkeeping only: reservations count entries in the map and
        /// entries taken out for a publish in flight alike, and release
        /// only when the entry drops.
        #[test]
        fn reservation_counts_in_flight_takes_until_the_entry_drops() {
            let reserved = Rc::new(Cell::new(0));
            let mut held: Vec<ScheduledReservation> = Vec::new();
            for _ in 0..MAX_RETAINED_SCHEDULED_PREPARED {
                held.push(ScheduledReservation::new(reserved.clone()));
            }
            assert_eq!(reserved.get(), MAX_RETAINED_SCHEDULED_PREPARED);
            assert!(!scheduled_capacity_available(&reserved));

            // Taking an entry out for a publish keeps its reservation, and
            // putting it back changes nothing.
            let in_flight = held.pop().expect("a held reservation");
            assert_eq!(reserved.get(), MAX_RETAINED_SCHEDULED_PREPARED);
            assert!(!scheduled_capacity_available(&reserved));
            held.push(in_flight);
            assert_eq!(reserved.get(), MAX_RETAINED_SCHEDULED_PREPARED);

            // A finished publish drops the entry and releases the slot.
            drop(held.pop().expect("a held reservation"));
            assert_eq!(reserved.get(), MAX_RETAINED_SCHEDULED_PREPARED - 1);
            assert!(scheduled_capacity_available(&reserved));

            // Discarding a retained entry releases the same way.
            drop(held.pop().expect("a held reservation"));
            assert_eq!(reserved.get(), MAX_RETAINED_SCHEDULED_PREPARED - 2);
        }
    }
}

pub(crate) use core_client::{CoreClient, Unwaited};

/// Observation of the supervised run loop started by `run()`.
///
/// Owned by the client wrapper, written once by the run task at the point of
/// termination, read by any number of `waitForRunCompletion()` observers. A
/// result that arrives before any observer registered stays stored, so a late
/// waiter reads the same completion. `live_generation` keys the stored result
/// to the `run()` call that produced it: a stale task finishing after a newer
/// run started cannot rewrite the newer observation, and later client
/// activity (`disconnect()`, `reconnect()`) never touches it.
#[derive(Default)]
pub(crate) struct RunObservation {
    started_runs: u64,
    live_generation: Option<u64>,
    completed: Option<crate::result_types::RunCompletionResult>,
    waiters: Vec<futures::channel::oneshot::Sender<crate::result_types::RunCompletionResult>>,
    host_torn_down: bool,
}

const TEARDOWN_DISCONNECT: u8 = 1;
const TEARDOWN_LOGOUT: u8 = 2;

struct TeardownGate {
    state: Mutex<TeardownState>,
}

struct TeardownState {
    running: bool,
    complete: bool,
    waiters: Vec<oneshot::Sender<()>>,
}

enum TeardownAdmission {
    Owner,
    Waiting(oneshot::Receiver<()>),
    Complete,
}

impl TeardownGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(TeardownState {
                running: false,
                complete: false,
                waiters: Vec::new(),
            }),
        }
    }

    fn admit(&self) -> TeardownAdmission {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.complete {
            return TeardownAdmission::Complete;
        }
        if state.running {
            let (sender, receiver) = oneshot::channel();
            state.waiters.push(sender);
            return TeardownAdmission::Waiting(receiver);
        }
        state.running = true;
        TeardownAdmission::Owner
    }

    fn complete(&self) {
        let waiters = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.running = false;
            state.complete = true;
            core::mem::take(&mut state.waiters)
        };
        for waiter in waiters {
            let _ = waiter.send(());
        }
    }

    fn is_running(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).running
    }
}

/// Socket-owned native backend. One owner per socket: every client
/// generation created with it clones the same in-WASM backend, so the
/// paired session survives transport-client free()/recreate cycles.
/// The handle exposes no state accessor; dropping it (JS `free()` at
/// socket end) drops the backend once the last client Arc is gone.
/// Ownership contract: at most one live client may hold an owner at a
/// time — claiming an already-claimed owner is a construction error,
/// and the holding client's drop releases the claim. There is no
/// token, registry, or cross-socket sharing mechanism.
#[wasm_bindgen]
pub struct NativeStoreOwner {
    inner: Arc<NativeStoreOwnerInner>,
}

/// Shared inner state. The claim flag lives here, not on the JS-facing
/// handle, so the holding client's drop can release it exactly once.
pub(crate) struct NativeStoreOwnerInner {
    backend: Arc<dyn wacore::store::traits::Backend>,
    /// Live claim holders: the owning client plus any admitted
    /// teardown/connect future that cloned the guard. The owner is
    /// claimable only at zero; every guard drop decrements exactly once.
    holders: std::sync::atomic::AtomicUsize,
}

impl NativeStoreOwnerInner {
    fn release(&self) {
        self.holders
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// RAII claim on an owner. A construction that fails after claiming
/// drops the guard on the way out and releases the claim; the client
/// holds the same guard, so its drop releases exactly once. Futures
/// admitted by the client (teardown, connect) clone the guard, so the
/// claim survives the wrapper's drop until that work itself drops.
pub(crate) struct NativeStoreOwnerClaim {
    inner: Arc<NativeStoreOwnerInner>,
}

impl Clone for NativeStoreOwnerClaim {
    fn clone(&self) -> Self {
        self.inner
            .holders
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl Drop for NativeStoreOwnerClaim {
    fn drop(&mut self) {
        self.inner.release();
    }
}

/// Signals connection-reader completion after releasing its claim
/// clone. Captured by the spawned reader task, so an abort or a normal
/// exit both drop it exactly once and in that order.
pub(crate) struct ReaderDoneGuard {
    claim: Option<NativeStoreOwnerClaim>,
    done: async_channel::Sender<()>,
}

impl Drop for ReaderDoneGuard {
    fn drop(&mut self) {
        drop(self.claim.take());
        let _ = self.done.try_send(());
    }
}

#[wasm_bindgen]
impl NativeStoreOwner {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(NativeStoreOwnerInner {
                backend: crate::js_backend::new_in_memory_backend(),
                holders: std::sync::atomic::AtomicUsize::new(0),
            }),
        }
    }
}

impl Default for NativeStoreOwner {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeStoreOwner {
    fn claim(
        &self,
    ) -> Result<
        (
            Arc<dyn wacore::store::traits::Backend>,
            NativeStoreOwnerClaim,
        ),
        crate::errors::BridgeError,
    > {
        self.inner
            .holders
            .compare_exchange(
                0,
                1,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .map_err(|_| crate::errors::BridgeError::InvalidArgument {
                field: "nativeStoreOwner".into(),
                reason: "native store owner already backs a live client".into(),
            })?;
        Ok((
            self.inner.backend.clone(),
            NativeStoreOwnerClaim {
                inner: self.inner.clone(),
            },
        ))
    }
}

/// Opaque handle to the WhatsApp client.
/// `free()` consumes the handle and cancels pending operations as `not-connected`.
/// Await `disconnect()` or `logout()` first when persistence must finish.
#[wasm_bindgen]
pub struct WasmWhatsAppClient {
    client: CoreClient,
    /// Coordinates an asynchronous host disconnect callback with teardown.
    transport_callback_state: Arc<crate::js_transport::HostCallbackState>,
    #[allow(dead_code)]
    runtime: Arc<dyn wacore::runtime::Runtime>,
    run_observation: Arc<Mutex<RunObservation>>,
    sync_rx: Option<async_channel::Receiver<whatsapp_rust::sync_task::MajorSyncTask>>,
    /// Handle to the bridge-owned background saver task. Aborted on
    /// `disconnect()` so the in-flight 5s `sleep` doesn't keep the Node.js
    /// event loop alive.
    saver_handle: Rc<RefCell<Option<wacore::runtime::AbortHandle>>>,
    /// Spawned by `run()`; aborted on `Drop` so a `free()` without prior
    /// `disconnect()` doesn't leave the loop polling against the dropped
    /// wrapper.
    run_handle: Rc<RefCell<Option<wacore::runtime::AbortHandle>>>,
    /// Spawned by `connect()` to read the single connection it established.
    /// Aborted on `Drop` for the same reason as `run_handle`.
    connection_handle: Rc<RefCell<Option<wacore::runtime::AbortHandle>>>,
    /// Completion signal of the spawned connection reader, set by
    /// `prepare_connect` and taken by teardown futures that join it.
    connection_reader_done: Rc<RefCell<Option<async_channel::Receiver<()>>>>,
    /// Whether the manual `connect()` task completed its handshake. A pending
    /// handshake is aborted by the explicit disconnect barrier; an established
    /// reader is allowed to observe the core's normal shutdown.
    connection_established: Arc<std::sync::atomic::AtomicBool>,
    sync_worker_handle: Rc<RefCell<Option<wacore::runtime::AbortHandle>>>,
    /// Ownership token for the JS event sink. Dropping the wrapper removes the
    /// handler from the core event bus.
    _event_subscription: Option<wacore::types::events::Subscription>,
    /// Admits exactly one terminal teardown and lets concurrent callers wait
    /// without holding a bridge lock across host callbacks.
    teardown_gate: Arc<TeardownGate>,
    /// The stronger logout request wins when it is admitted before disconnect.
    teardown_kind: Arc<std::sync::atomic::AtomicU8>,
    /// At most one raw-node forwarding lease backs the boolean host API.
    raw_node_lease: Mutex<Option<whatsapp_rust::RawNodeLease>>,
    /// Core task allocation attribution; present only in diagnostics builds.
    alloc_meter: Option<Arc<wacore::stats::AllocMeter>>,
    /// Claimed native-store owner, when this client was created through
    /// one. The guard releases the claim when this field drops, after
    /// which the same owner may back the next generation.
    native_store_owner: Option<NativeStoreOwnerClaim>,
}

// The exported surface is split across per-domain child modules, each with
// its own `#[wasm_bindgen] impl WasmWhatsAppClient` block. wasm-bindgen
// accepts several impl blocks for one type, and a child module reaches this
// module's private fields and helpers, so the split costs no visibility.
// Each optional one is a Cargo feature, on by default; connection and
// messaging are not optional. See `[features]` in Cargo.toml.
#[cfg(feature = "client-business")]
mod business;
#[cfg(feature = "client-chat-actions")]
mod chat_actions;
#[cfg(feature = "client-chat-theme")]
mod chat_theme;
mod connection;
#[cfg(feature = "client-contacts")]
mod contacts;
#[cfg(feature = "client-groups")]
mod groups;
#[cfg(feature = "client-media")]
mod media;
mod messaging;
#[cfg(feature = "client-newsletter")]
mod newsletter;
#[cfg(feature = "client-signal")]
mod signal;

impl Drop for WasmWhatsAppClient {
    /// `free()` is synchronous and cannot await the core's asynchronous
    /// teardown. It therefore only aborts bridge-owned tasks; it must not call
    /// `disconnect()` after the wrapper has been disposed. Hosts should await
    /// `disconnect()` or `logout()` before `free()` when they need the
    /// persistence and transport barrier.
    fn drop(&mut self) {
        // The native-store claim guard field drops with this struct and
        // releases the claim exactly once; the next generation may claim
        // the same owner as soon as this handle is gone.
        self.client.cancel_operations();
        // A logout admitted before free owns the core connection until its
        // deregistration IQ and disconnect finish. Its future keeps the task
        // slots alive; aborting them here would turn logout into a local-only
        // shutdown.
        let logout_in_flight = self
            .teardown_kind
            .load(std::sync::atomic::Ordering::Acquire)
            == TEARDOWN_LOGOUT
            && self.teardown_gate.is_running();
        if !logout_in_flight {
            // Publish shutdown synchronously so detached core workers stop
            // without entering the asynchronous disconnect path.
            self.client
                .unwaited(Unwaited::ThisSocket)
                .signal_shutdown_sync();

            for slot in [
                &self.saver_handle,
                &self.run_handle,
                &self.connection_handle,
                &self.sync_worker_handle,
            ] {
                let handle = slot.borrow_mut().take();
                if let Some(handle) = handle {
                    handle.abort();
                }
            }
        }

        // A pending `waitForRunCompletion()` must not outlive the client it
        // observes. Dropping the senders cancels the receivers, which the
        // waiters report as `not-connected`.
        let mut observation = self
            .run_observation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        observation.host_torn_down = true;
        observation.waiters.clear();
    }
}

// Disposal wins before polling an unstarted operation. Once polled, cancellation
// drops the future, not effects the core has already committed. Explicit logout
// and disconnect use their existing owned teardown barriers instead.
fn client_operation(
    cancelled: async_channel::Receiver<()>,
    operation: impl std::future::Future<Output = Result<JsValue, JsValue>> + 'static,
) -> js_sys::Promise {
    settle_client_operation(cancelled, Box::pin(operation))
}

// One cancellation future serves every operation, rather than emitting the
// Promise/selection machinery again for each concrete operation future.
fn settle_client_operation(
    cancelled: async_channel::Receiver<()>,
    operation: std::pin::Pin<Box<dyn std::future::Future<Output = Result<JsValue, JsValue>>>>,
) -> js_sys::Promise {
    wasm_bindgen_futures::future_to_promise(async move {
        match futures::future::select(Box::pin(cancelled.recv()), operation).await {
            futures::future::Either::Left(_) => {
                Err(crate::errors::BridgeError::NotConnected.into())
            }
            futures::future::Either::Right((result, _)) => result,
        }
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Poll vote decryption — standalone functions (not on WasmWhatsAppClient)
// ---------------------------------------------------------------------------

/// Decrypt a poll vote. Returns selected option names as a string array.
#[wasm_bindgen(js_name = decryptPollVote)]
pub fn decrypt_poll_vote(
    enc_payload: &[u8],
    enc_iv: &[u8],
    message_secret: &[u8],
    poll_msg_id: &str,
    poll_creator_jid: &str,
    voter_jid: &str,
    option_names: Vec<String>,
) -> Result<Vec<String>, crate::errors::BridgeError> {
    let creator = parse_jid(poll_creator_jid)?;
    let voter = parse_jid(voter_jid)?;

    // Client-less context: no LID/PN swap fallback available (that needs a
    // `Client`), so call the underlying primitive directly with `None`.
    let creator_str = creator.to_non_ad().to_string();
    let voter_str = voter.to_non_ad().to_string();
    let selected_hashes = wacore::poll::decrypt_poll_vote_with_fallback(
        wacore::poll::PollVoteCiphertext {
            enc_payload,
            enc_iv,
        },
        message_secret,
        poll_msg_id,
        wacore::poll::PollVoteAddressing {
            poll_creator_jid: &creator_str,
            voter_jid: &voter_str,
        },
        None,
    )?;

    // Map hashes back to option names
    let option_map: Vec<([u8; 32], &str)> = option_names
        .iter()
        .map(|n| (wacore::poll::compute_option_hash(n), n.as_str()))
        .collect();

    let mut result = Vec::new();
    for hash in &selected_hashes {
        if let Ok(hash_arr) = <[u8; 32]>::try_from(hash.as_slice())
            && let Some((_, name)) = option_map.iter().find(|(h, _)| *h == hash_arr)
        {
            result.push(name.to_string());
        }
    }
    Ok(result)
}

/// Parse a JID string, returning a JS error on failure.
fn parse_jid(jid: &str) -> Result<Jid, crate::errors::BridgeError> {
    jid.parse().map_err(crate::errors::BridgeError::from)
}

/// Deserialize a typed parameter, naming the field when the shape is wrong.
///
/// Taking these as `JsValue` rather than through `#[tsify(from_wasm_abi)]` is
/// what makes a bad argument a rejection: tsify's generated `FromWasmAbi`
/// throws from inside the async shim, where the throw escapes as an uncaught
/// exception and leaves the promise pending for good. The declared TypeScript
/// type is preserved by `unchecked_param_type` on the parameter.
fn from_js_input<T: serde::de::DeserializeOwned>(
    field: &'static str,
    value: JsValue,
) -> Result<T, crate::errors::BridgeError> {
    serde_wasm_bindgen::from_value(value).map_err(|e| crate::errors::BridgeError::InvalidArgument {
        field: field.into(),
        reason: e.to_string(),
    })
}

/// Take a parameter declared as an imported JS class, naming the field when it
/// cannot do what this code is about to ask of it.
///
/// The same trap [`from_js_input`] exists for, reached the other way:
/// wasm-bindgen casts an imported type *unchecked*, so a plain object is
/// accepted at the boundary and fails much deeper, where the throw escapes the
/// async shim as an uncaught exception and the promise stays pending for good.
/// `unchecked_param_type` keeps the declared TypeScript type.
///
/// The test is for `method` rather than for `instanceof`, because `instanceof`
/// asks the wrong question. A stream from an iframe, a worker, or a WHATWG
/// ponyfill is a working stream carrying a different realm's constructor, and
/// brand-checking would start rejecting arguments that used to run fine.
///
/// And it *calls* the method rather than merely finding it, because a plain
/// object can borrow `ReadableStream.prototype.getReader` and satisfy any
/// check short of running it. Through `Reflect` the throw is a `Result`;
/// through the stream machinery it would be the uncaught exception again.
fn from_js_class<T: JsCast>(
    field: &'static str,
    expected: &str,
    method: &str,
    value: JsValue,
) -> Result<T, crate::errors::BridgeError> {
    let refuse = |detail: String| crate::errors::BridgeError::InvalidArgument {
        field: field.into(),
        reason: format!("must be a usable {expected}: {detail}"),
    };

    let lock = call_no_args(&value, method).map_err(refuse)?;
    // Hand it straight back. The stream has to reach `wasm_streams` unlocked,
    // and one whose lock will not release is no more usable than one that
    // could not produce it.
    call_no_args(&lock, "releaseLock").map_err(refuse)?;

    Ok(value.unchecked_into())
}

/// Call `target[method]()`, describing rather than raising anything that goes
/// wrong. Both halves are catchable: `Reflect::get` errors on a primitive or on
/// `null` instead of panicking, and `call0` is a `catch` binding, so a throw
/// comes back as a value instead of unwinding out of the shim.
fn call_no_args(target: &JsValue, method: &str) -> Result<JsValue, String> {
    let member = js_sys::Reflect::get(target, &JsValue::from_str(method))
        .ok()
        .filter(JsValue::is_function)
        .ok_or_else(|| format!("nothing callable at .{method}()"))?;

    member
        .unchecked_into::<js_sys::Function<fn() -> JsValue>>()
        .call0(target)
        .map_err(|thrown| {
            let detail = thrown
                .dyn_ref::<js_sys::Error>()
                .map(|error| String::from(error.message()))
                .unwrap_or_else(|| format!("{thrown:?}"));
            format!(".{method}() threw {detail}")
        })
}

// ---------------------------------------------------------------------------
// Node ↔ BinaryNode conversion
// ---------------------------------------------------------------------------
// The host-facing binary-node object uses `{ tag, attrs, content }`, while
// wacore's `Node` stores compact attributes and tagged content. These
// converters preserve the neutral wire representation across the boundary.

/// Convert a JS `BinaryNode` object to a wacore `Node`.
fn js_to_node(val: &JsValue) -> Result<wacore_binary::node::Node, crate::errors::BridgeError> {
    use std::borrow::Cow;
    use wacore_binary::node::{Attrs, Node, NodeContent, NodeValue};

    let tag: String = js_sys::Reflect::get(val, &"tag".into())
        .map_err(|e| crate::errors::internal(format!("missing tag: {e:?}")))?
        .as_string()
        .ok_or_else(|| crate::errors::internal("tag must be a string"))?;

    // Parse attrs: Record<string, string> → Vec<(Cow, NodeValue)>
    let attrs_val = js_sys::Reflect::get(val, &"attrs".into()).unwrap_or(JsValue::UNDEFINED);
    let mut attrs = Attrs::new();
    if attrs_val.is_object() && !attrs_val.is_undefined() && !attrs_val.is_null() {
        let keys = js_sys::Object::keys(&js_sys::Object::from(attrs_val.clone()));
        for i in 0..keys.length() {
            let key = keys.get(i).as_string().unwrap_or_default();
            let value = js_sys::Reflect::get(&attrs_val, &key.as_str().into())
                .unwrap_or(JsValue::UNDEFINED);
            let val_str = value.as_string().unwrap_or_default();
            // Try to parse as JID if it contains '@'
            if val_str.contains('@')
                && let Ok(jid) = val_str.parse::<wacore_binary::jid::Jid>()
            {
                attrs.push(Cow::Owned(key), NodeValue::Jid(jid));
                continue;
            }
            attrs.push(Cow::Owned(key), NodeValue::String(val_str.into()));
        }
    }

    // Parse content
    let content_val = js_sys::Reflect::get(val, &"content".into()).unwrap_or(JsValue::UNDEFINED);
    let content = if content_val.is_undefined() || content_val.is_null() {
        None
    } else if content_val.is_string() {
        Some(NodeContent::String(
            content_val.as_string().unwrap_or_default().into(),
        ))
    } else if content_val.is_instance_of::<js_sys::Uint8Array>() {
        let arr = js_sys::Uint8Array::from(content_val);
        Some(NodeContent::Bytes(arr.to_vec()))
    } else if js_sys::Array::is_array(&content_val) {
        let arr = js_sys::Array::from(&content_val);
        let mut children = Vec::with_capacity(arr.length() as usize);
        for i in 0..arr.length() {
            children.push(js_to_node(&arr.get(i))?);
        }
        Some(NodeContent::Nodes(children))
    } else {
        None
    };

    Ok(Node::new(Cow::Owned(tag), attrs, content))
}

/// Strict one-pass conversion for the pure codec export. Unlike
/// [`js_to_node`] (the lenient send-path conversion, unchanged), every
/// level must match the public node shape exactly: a string tag,
/// string-valued attributes, and content that is a string, bytes, a
/// child array, or absent/null. Anything else is the caller's invalid
/// argument — never a silently coerced or dropped field. Each property
/// is read once; nothing is validated-then-reread or cloned ahead.
fn js_to_node_strict(
    val: &JsValue,
) -> Result<wacore_binary::node::Node, crate::errors::BridgeError> {
    use std::borrow::Cow;
    use wacore_binary::node::{Attrs, Node, NodeContent, NodeValue};

    let invalid = |reason: String| crate::errors::invalid_arg("node", reason);
    if !val.is_object() || js_sys::Array::is_array(val) {
        return Err(invalid(
            "node must be an object with tag, attrs, and content".to_owned(),
        ));
    }
    let tag = js_sys::Reflect::get(val, &"tag".into())
        .map_err(|e| invalid(format!("missing tag: {e:?}")))?
        .as_string()
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| invalid("tag must be a non-empty string".to_owned()))?;

    let attrs_val = js_sys::Reflect::get(val, &"attrs".into())
        .map_err(|e| invalid(format!("malformed attrs: {e:?}")))?;
    let mut attrs = Attrs::new();
    if !attrs_val.is_undefined() && !attrs_val.is_null() {
        if !attrs_val.is_object() || js_sys::Array::is_array(&attrs_val) {
            return Err(invalid("attrs must be an object of strings".to_owned()));
        }
        // Enumerate catchably: `Object::keys` is a foreign call whose
        // exceptions would panic across the boundary instead of
        // refusing as invalid input. `Reflect::own_keys` returns its
        // failures as `Err`; filtering by own-property enumerability
        // keeps the `Object.keys` contract (own enumerable strings).
        let keys = js_sys::Reflect::own_keys(&attrs_val)
            .map_err(|e| invalid(format!("malformed attrs: {e:?}")))?;
        for i in 0..keys.length() {
            let key_js = keys.get(i);
            let Some(key) = key_js.as_string() else {
                continue;
            };
            // `attrs_val` passed the object check above, so this cast
            // is the same unchecked wrapper the byte branch uses; the
            // descriptor API takes `&Object<_>` rather than `&JsValue`.
            let attrs_obj = attrs_val.unchecked_ref::<js_sys::Object>();
            let descriptor = js_sys::Reflect::get_own_property_descriptor(attrs_obj, &key_js)
                .map_err(|e| invalid(format!("malformed attr {key}: {e:?}")))?;
            if descriptor.is_undefined() {
                continue;
            }
            let enumerable = js_sys::Reflect::get(&descriptor, &"enumerable".into())
                .map_err(|e| invalid(format!("malformed attr {key}: {e:?}")))?
                .as_bool();
            if enumerable != Some(true) {
                continue;
            }
            let value = js_sys::Reflect::get(&attrs_val, &key.as_str().into())
                .map_err(|e| invalid(format!("malformed attr {key}: {e:?}")))?;
            let val_str = value
                .as_string()
                .ok_or_else(|| invalid(format!("attr {key} must be a string")))?;
            if val_str.contains('@')
                && let Ok(jid) = val_str.parse::<wacore_binary::jid::Jid>()
            {
                attrs.push(Cow::Owned(key), NodeValue::Jid(jid));
                continue;
            }
            attrs.push(Cow::Owned(key), NodeValue::String(val_str.into()));
        }
    }

    let content_val = js_sys::Reflect::get(val, &"content".into())
        .map_err(|e| invalid(format!("malformed content: {e:?}")))?;
    let content = if content_val.is_undefined() || content_val.is_null() {
        None
    } else if content_val.is_string() {
        Some(NodeContent::String(
            content_val.as_string().unwrap_or_default().into(),
        ))
    } else if content_val.is_instance_of::<js_sys::Uint8Array>() {
        // `unchecked_ref` wraps the caller's typed array without the
        // copying constructor `Uint8Array::from` performs; `to_vec` is
        // then the single owned copy the Rust node requires.
        let arr = content_val.unchecked_ref::<js_sys::Uint8Array>();
        Some(NodeContent::Bytes(arr.to_vec()))
    } else if js_sys::Array::is_array(&content_val) {
        // Indexed traversal without `Array::from`: that constructor
        // copies the array and runs the JS iterator protocol, so a
        // throwing getter or iterator would panic across the boundary
        // instead of refusing as invalid input. Reading the length and
        // each index through `Reflect` keeps every failure catchable.
        // The cast is sound after the `is_array` check above and wraps
        // the caller's array without copying it.
        let arr = content_val.unchecked_ref::<js_sys::Array>();
        let length_f64 = js_sys::Reflect::get(arr, &"length".into())
            .map_err(|e| invalid(format!("malformed content: {e:?}")))?
            .as_f64()
            .ok_or_else(|| invalid("content length must be a number".to_owned()))?;
        if !length_f64.is_finite()
            || length_f64 < 0.0
            || length_f64.fract() != 0.0
            || length_f64 > u32::MAX as f64
        {
            return Err(invalid("content length is out of range".to_owned()));
        }
        let length = length_f64 as u32;
        let mut children = Vec::with_capacity((length as usize).min(1024));
        for i in 0..length {
            let child = js_sys::Reflect::get(arr, &JsValue::from(i))
                .map_err(|e| invalid(format!("malformed content element {i}: {e:?}")))?;
            children.push(js_to_node_strict(&child)?);
        }
        Some(NodeContent::Nodes(children))
    } else {
        return Err(invalid(
            "content must be a string, bytes, an array of child nodes, or absent".to_owned(),
        ));
    };

    Ok(Node::new(Cow::Owned(tag), attrs, content))
}

/// Encode a `{ tag, attrs, content }` binary node into its packed frame
/// bytes, format byte included, using the core binary codec. Purely
/// serial: no client, connection, or key state is involved.
#[wasm_bindgen(js_name = encodeBinaryNode)]
pub fn encode_binary_node(node: JsValue) -> Result<Vec<u8>, crate::errors::BridgeError> {
    // The strict converter owns shape validation at this boundary:
    // every malformed level — including properties whose getters
    // throw — refuses as the caller's invalid argument on `node`,
    // never as an internal fault and never as silently dropped data.
    let node = js_to_node_strict(&node)?;
    wacore_binary::marshal::marshal(&node)
        .map_err(|error| crate::errors::invalid_arg("node", error.to_string()))
}

/// Decode packed binary node frame bytes, compressed or plain, back into
/// a `{ tag, attrs, content }` node. Purely serial, the mirror of
/// [`encode_binary_node`].
#[wasm_bindgen(js_name = decodeBinaryNode)]
pub fn decode_binary_node(bytes: &[u8]) -> Result<JsValue, crate::errors::BridgeError> {
    let unpacked = wacore_binary::util::unpack(bytes)
        .map_err(|error| crate::errors::invalid_arg("bytes", error.to_string()))?;
    let decoded = wacore_binary::marshal::unmarshal_ref(&unpacked)
        .map_err(|error| crate::errors::invalid_arg("bytes", error.to_string()))?;
    node_ref_to_js(&decoded).map_err(|error| {
        crate::errors::internal(format!("decoded node did not cross back: {error:?}"))
    })
}

#[cfg(test)]
mod node_roundtrip_tests {
    use super::*;

    use wasm_bindgen_test::wasm_bindgen_test as test;

    /// A `{ tag, attrs, content }` node with `count` attributes, the shape a
    /// host hands `sendNode`. Values carry no `@` so none is read as a JID.
    fn js_node(count: usize) -> JsValue {
        const KEYS: [&str; 5] = ["to", "id", "type", "t", "edit"];
        let attrs = js_sys::Object::new();
        for (i, key) in KEYS.iter().take(count).enumerate() {
            js_sys::Reflect::set(&attrs, &(*key).into(), &format!("v{i}").into())
                .expect("the attribute object accepts a key");
        }
        let node = js_sys::Object::new();
        js_sys::Reflect::set(&node, &"tag".into(), &"message".into()).expect("tag is settable");
        js_sys::Reflect::set(&node, &"attrs".into(), &attrs.into()).expect("attrs is settable");
        js_sys::Reflect::set(&node, &"content".into(), &"body".into())
            .expect("content is settable");
        node.into()
    }

    fn attrs_of(node: &JsValue) -> Vec<(String, String)> {
        let attrs = js_sys::Reflect::get(node, &"attrs".into()).expect("the node carries attrs");
        let keys = js_sys::Object::keys(&js_sys::Object::from(attrs.clone()));
        (0..keys.length())
            .map(|i| {
                let key = keys.get(i).as_string().expect("attribute keys are strings");
                let value = js_sys::Reflect::get(&attrs, &key.as_str().into())
                    .expect("the key was just listed")
                    .as_string()
                    .expect("attribute values cross as strings");
                (key, value)
            })
            .collect()
    }

    /// Attribute storage is inline up to three and spills at four
    /// (whatsapp-rust #1253). Both sides of that boundary have to survive the
    /// bridge's own conversions, so exercise the encode and the zero-copy
    /// decode path at three and at four.
    #[test]
    fn attributes_survive_the_inline_and_the_spilled_layout() {
        for count in [3, 4] {
            let sent = js_node(count);
            let node = js_to_node(&sent).expect("the JS node converts");
            let packed = wacore_binary::marshal::marshal(&node).expect("the node marshals");
            let decoded = wacore_binary::marshal::unmarshal_packed_ref(&packed)
                .expect("marshal output unmarshals");
            let back = node_ref_to_js(&decoded).expect("the decoded node crosses back");

            assert_eq!(attrs_of(&back), attrs_of(&sent), "{count} attributes");
            assert_eq!(
                js_sys::Reflect::get(&back, &"tag".into())
                    .expect("the node carries a tag")
                    .as_string(),
                Some("message".to_owned()),
            );
        }
    }
}

/// Convert an array of wacore Nodes to JS BinaryNode array.
fn nodes_to_js_array(nodes: &[wacore_binary::node::Node]) -> Result<JsValue, JsValue> {
    let arr = js_sys::Array::new_with_length(nodes.len() as u32);
    for (i, node) in nodes.iter().enumerate() {
        arr.set(i as u32, node_to_js(node)?);
    }
    Ok(arr.into())
}

/// Base64-URL-safe (no padding) encoding for upload tokens.
fn base64_url_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// Check if an HTTP status code is a media auth error (401/403).
fn is_auth_error(status: u16) -> bool {
    matches!(status, 401 | 403)
}

/// Consume a JS ReadableStream and upload via the HTTP client.
///
/// Buffers the stream into memory because `HttpClient::execute` takes `Vec<u8>`.
async fn stream_upload_via_js(
    client: &whatsapp_rust::Client,
    url: &str,
    body_stream: JsValue,
) -> Result<wacore::net::HttpResponse, crate::errors::BridgeError> {
    use futures::StreamExt;

    let rs = wasm_streams::ReadableStream::from_raw(body_stream.unchecked_into());
    let mut stream = rs.into_stream();

    let mut body_bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let arr = js_sys::Uint8Array::new(&chunk);
        let start = body_bytes.len();
        body_bytes.resize(start + arr.length() as usize, 0);
        arr.copy_to(&mut body_bytes[start..]);
    }

    let request = wacore::net::HttpRequest::post(url.to_string())
        .with_header("Content-Type", "application/octet-stream")
        .with_header("Origin", "https://web.whatsapp.com")
        .with_body(body_bytes);

    client
        .http_client()
        .execute(request)
        .await
        .map_err(Into::into)
}

fn parse_jid_and_msg_bytes(
    jid: &str,
    bytes: &[u8],
) -> Result<(Jid, waproto::whatsapp::Message), crate::errors::BridgeError> {
    let to = parse_jid(jid)?;
    let msg = waproto::codec::message_decode(bytes)
        .map_err(|e| crate::errors::internal(format!("invalid message bytes: {e}")))?;
    Ok((to, msg))
}

#[inline]
fn freshness(refresh: bool) -> whatsapp_rust::Freshness {
    if refresh {
        whatsapp_rust::Freshness::Refresh
    } else {
        whatsapp_rust::Freshness::CachePreferred
    }
}

fn js_node_array_to_vec(
    nodes: JsBinaryNodeArray,
) -> Result<Vec<wacore_binary::node::Node>, crate::errors::BridgeError> {
    let nodes: JsValue = nodes.into();
    if !js_sys::Array::is_array(&nodes) {
        return Err(crate::errors::internal("extra nodes must be an array"));
    }

    let nodes = js_sys::Array::from(&nodes);
    let mut result = Vec::with_capacity(nodes.length() as usize);
    for node in nodes.iter() {
        result.push(js_to_node(&node)?);
    }
    Ok(result)
}

#[cfg(test)]
mod enum_string_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    /// The strings are the contract, so they are written out here rather than
    /// derived. A test that recomputed them from the same source would pass
    /// through any rename, which is the failure these mappings exist to stop.
    #[test]
    fn every_variant_keeps_its_spelling() {
        use whatsapp_rust::features::{
            NewsletterRole as R, NewsletterState as S, NewsletterVerification as V,
        };

        assert_eq!(newsletter_verification_str(&V::Verified), "Verified");
        assert_eq!(newsletter_verification_str(&V::Unverified), "Unverified");

        assert_eq!(newsletter_state_str(&S::Active), "Active");
        assert_eq!(newsletter_state_str(&S::Suspended), "Suspended");
        assert_eq!(newsletter_state_str(&S::Geosuspended), "Geosuspended");

        assert_eq!(newsletter_role_str(&R::Owner), "Owner");
        assert_eq!(newsletter_role_str(&R::Admin), "Admin");
        assert_eq!(newsletter_role_str(&R::Subscriber), "Subscriber");
        assert_eq!(newsletter_role_str(&R::Guest), "Guest");
    }

    #[test]
    fn connect_failure_reasons_keep_their_spelling() {
        use wacore::types::events::ConnectFailureReason as R;

        for (reason, expected) in [
            (R::Generic, "Generic"),
            (R::LoggedOut, "LoggedOut"),
            (R::TempBanned, "TempBanned"),
            (R::AccountLocked, "AccountLocked"),
            (R::UnknownLogout, "UnknownLogout"),
            (R::ClientOutdated, "ClientOutdated"),
            (R::BadUserAgent, "BadUserAgent"),
            (R::CatExpired, "CatExpired"),
            (R::CatInvalid, "CatInvalid"),
            (R::NotFound, "NotFound"),
            (R::ClientUnknown, "ClientUnknown"),
            (R::InternalServerError, "InternalServerError"),
            (R::Experimental, "Experimental"),
            (R::ServiceUnavailable, "ServiceUnavailable"),
        ] {
            assert_eq!(connect_failure_reason_str(&reason), expected);
        }
    }

    /// The code the core could not name still has to reach the host: a
    /// failure it cannot identify is one it cannot report.
    #[test]
    fn an_unnamed_failure_carries_its_code() {
        use wacore::types::events::ConnectFailureReason as R;

        assert_eq!(connect_failure_reason_str(&R::Unknown(499)), "Unknown(499)");
    }
}

// ---------------------------------------------------------------------------
// Cache config builder
// ---------------------------------------------------------------------------

/// Build a Rust `CacheConfig` from an optional JS `CacheConfig` object.
/// Omitted fields keep their defaults.
fn build_cache_config(js: Option<&JsValue>) -> Result<whatsapp_rust::CacheConfig, JsValue> {
    use crate::js_cache_store::JsCacheStoreAdapter;

    let mut config = whatsapp_rust::CacheConfig::default();

    let js = match js {
        Some(v) if !v.is_null() && !v.is_undefined() => v,
        _ => return Ok(config),
    };

    // Global store (applied to all pluggable caches unless overridden per-cache)
    let global_store = js_sys::Reflect::get(js, &"store".into())
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
        .and_then(|v| {
            JsCacheStoreAdapter::from_js(&v)
                .ok()
                .map(|a| Arc::new(a) as Arc<dyn whatsapp_rust::CacheStore>)
        });

    if let Some(ref store) = global_store {
        config.cache_stores = whatsapp_rust::CacheStores::all(store.clone());
    }

    // Per-cache overrides
    apply_cache_entry(
        js,
        "group",
        &mut config.group_cache,
        &mut config.cache_stores.group_cache,
    )?;
    apply_cache_entry(
        js,
        "deviceRegistry",
        &mut config.device_registry_cache,
        &mut config.cache_stores.device_registry_cache,
    )?;
    apply_cache_entry(
        js,
        "lidPn",
        &mut config.lid_pn_cache,
        &mut config.cache_stores.lid_pn_cache,
    )?;
    apply_cache_entry_simple(js, "recentMessages", &mut config.recent_messages)?;
    apply_cache_entry_simple(js, "messageRetry", &mut config.message_retry_counts)?;

    Ok(config)
}

/// Apply JS overrides to a cache entry that supports custom stores.
fn apply_cache_entry(
    parent: &JsValue,
    key: &str,
    entry: &mut whatsapp_rust::CacheEntryConfig,
    store_slot: &mut Option<std::sync::Arc<dyn whatsapp_rust::CacheStore>>,
) -> Result<(), JsValue> {
    use crate::js_cache_store::JsCacheStoreAdapter;

    let obj = match js_sys::Reflect::get(parent, &key.into()) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v,
        _ => return Ok(()),
    };

    apply_ttl_capacity(&obj, entry)?;

    // Per-cache store override (takes priority over global)
    if let Ok(store_val) = js_sys::Reflect::get(&obj, &"store".into())
        && !store_val.is_undefined()
        && !store_val.is_null()
        && let Ok(adapter) = JsCacheStoreAdapter::from_js(&store_val)
    {
        *store_slot = Some(Arc::new(adapter) as Arc<dyn whatsapp_rust::CacheStore>);
    }

    Ok(())
}

/// Apply JS overrides to a simple cache entry (no custom store support).
fn apply_cache_entry_simple(
    parent: &JsValue,
    key: &str,
    entry: &mut whatsapp_rust::CacheEntryConfig,
) -> Result<(), JsValue> {
    let obj = match js_sys::Reflect::get(parent, &key.into()) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v,
        _ => return Ok(()),
    };

    apply_ttl_capacity(&obj, entry)
}

/// Shared: apply ttlSecs and capacity from a JS object to a CacheEntryConfig.
/// Fractional seconds keep their sub-second precision, matching the
/// millisecond TTLs JS callers configure; non-positive values mean no
/// expiry, as before.
fn apply_ttl_capacity(
    obj: &JsValue,
    entry: &mut whatsapp_rust::CacheEntryConfig,
) -> Result<(), JsValue> {
    use std::time::Duration;

    if let Ok(ttl) = js_sys::Reflect::get(obj, &"ttlSecs".into())
        && let Some(secs) = ttl.as_f64()
    {
        entry.timeout = if secs > 0.0 {
            Some(Duration::try_from_secs_f64(secs).unwrap_or(Duration::MAX))
        } else {
            None
        };
    }

    if let Ok(cap) = js_sys::Reflect::get(obj, &"capacity".into())
        && let Some(c) = cap.as_f64()
    {
        entry.capacity = c as u64;
    }

    Ok(())
}

#[cfg(test)]
mod ttl_capacity_tests {
    use super::*;
    // Alias `#[test]` -> wasm_bindgen_test so these run on wasm32 via
    // `wasm-pack test --node` (the crate has no native test target).
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn entry_with_ttl(secs: f64) -> whatsapp_rust::CacheEntryConfig {
        let obj = js_sys::Object::new();
        js_sys::Reflect::set(&obj, &"ttlSecs".into(), &secs.into()).unwrap();
        let mut entry = whatsapp_rust::CacheEntryConfig::new(None, 0);
        apply_ttl_capacity(&obj.into(), &mut entry).unwrap();
        entry
    }

    #[test]
    fn fractional_seconds_keep_subsecond_precision() {
        use std::time::Duration;
        assert_eq!(
            entry_with_ttl(1.5).timeout,
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            entry_with_ttl(0.5).timeout,
            Some(Duration::from_millis(500))
        );
    }

    #[test]
    fn non_positive_seconds_mean_no_expiry() {
        assert_eq!(entry_with_ttl(0.0).timeout, None);
        assert_eq!(entry_with_ttl(-1.0).timeout, None);
    }
}

#[cfg(test)]
mod packed_batch_channel_tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    /// A receipt batch as the dispatch loop crosses it, with `id` inline so the
    /// bytes identify which batch a callback saw.
    fn cross_receipt_batch(id: &str, buffer: BatchBuffer) -> JsValue {
        let event = Event::Receipt(
            wacore::types::events::Receipt::builder()
                .source(wacore::types::message::MessageSource {
                    chat: "5511999@s.whatsapp.net".parse().expect("valid chat jid"),
                    sender: "5511999:9@s.whatsapp.net"
                        .parse()
                        .expect("valid sender jid"),
                    ..Default::default()
                })
                .message_ids(vec![id.into()])
                .timestamp(Default::default())
                .r#type(wacore::types::presence::ReceiptType::Delivered)
                .offline(false)
                .build(),
        );
        ReceiptWireBatch::with_encoder(|encoder| {
            encoder.begin();
            encoder.push(&event).expect("packs");
            encoder.finish(buffer).expect("crosses")
        })
    }

    /// A conforming host: it reads the batch and returns, keeping nothing.
    fn decoding_callback(seen: Rc<RefCell<Vec<String>>>) -> js_sys::Function {
        let closure = Closure::wrap(Box::new(move |batch: js_sys::Uint8Array| {
            seen.borrow_mut()
                .push(String::from_utf8_lossy(&batch.to_vec()).into_owned());
        }) as Box<dyn FnMut(js_sys::Uint8Array)>);
        closure.into_js_value().unchecked_into()
    }

    /// A host that keeps the typed array it was handed.
    fn retaining_callback(held: Rc<RefCell<Vec<js_sys::Uint8Array>>>) -> js_sys::Function {
        let closure = Closure::wrap(Box::new(move |batch: js_sys::Uint8Array| {
            held.borrow_mut().push(batch);
        }) as Box<dyn FnMut(js_sys::Uint8Array)>);
        closure.into_js_value().unchecked_into()
    }

    fn channel(
        copying: Option<js_sys::Function>,
        borrowing: Option<js_sys::Function>,
    ) -> PackedBatchChannelState {
        ReceiptWireBatch::with_encoder(|encoder| *encoder = ReceiptWireBatch::default());
        // Revocation is permanent and process-wide, so a test that provokes one
        // would otherwise decide the outcome of every test after it.
        crate::wire_batch::reset_borrowed_batches();
        PackedBatchChannelState { copying, borrowing }
    }

    /// A second kind delivered by the same host, as `from_js` builds the
    /// receipt and server-ack pair.
    fn sibling_channel(borrowing: js_sys::Function) -> PackedBatchChannelState {
        PackedBatchChannelState {
            copying: None,
            borrowing: Some(borrowing),
        }
    }

    /// A callback that returns synchronously the first time and promise-like
    /// afterwards, counting its own calls so no shared global can shift it.
    fn conditionally_async_callback(async_from: u32, thenable: JsValue) -> js_sys::Function {
        let calls = Cell::new(0u32);
        let closure = Closure::wrap(Box::new(move |_: js_sys::Uint8Array| -> JsValue {
            calls.set(calls.get() + 1);
            if calls.get() >= async_from {
                thenable.clone()
            } else {
                JsValue::UNDEFINED
            }
        }) as Box<dyn FnMut(js_sys::Uint8Array) -> JsValue>);
        closure.into_js_value().unchecked_into()
    }

    fn deliver(channel: &PackedBatchChannelState, id: &str) -> JsValue {
        let batch = cross_receipt_batch(id, channel.buffer());
        channel
            .call(&JsValue::NULL, ReceiptWireBatch::KIND, &batch)
            .expect("the callback returned");
        batch
    }

    /// Each callback sees its own batch: the shared buffer is rewritten only
    /// after the previous call has returned.
    #[test]
    fn a_borrowing_host_sees_its_own_batch_inside_each_callback() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let channel = channel(None, Some(decoding_callback(seen.clone())));

        for id in ["RCPT-A", "RCPT-B"] {
            assert_eq!(channel.buffer(), BatchBuffer::Borrowed);
            deliver(&channel, id);
        }

        let seen = seen.borrow();
        assert!(seen[0].contains("RCPT-A") && !seen[0].contains("RCPT-B"));
        assert!(seen[1].contains("RCPT-B") && !seen[1].contains("RCPT-A"));
    }

    /// The default path is untouched: without the opt-in every batch keeps its
    /// own buffer, so a host may hold one for as long as it likes.
    #[test]
    fn a_host_that_did_not_opt_in_keeps_a_buffer_per_batch() {
        let held = Rc::new(RefCell::new(Vec::new()));
        let channel = channel(Some(retaining_callback(held.clone())), None);

        for id in ["RCPT-A", "RCPT-B"] {
            assert_eq!(channel.buffer(), BatchBuffer::Owned);
            deliver(&channel, id);
        }

        let held = held.borrow();
        assert!(
            !js_sys::Object::is(&held[0].buffer().into(), &held[1].buffer().into()),
            "the batches shared a buffer"
        );
        assert!(String::from_utf8_lossy(&held[0].to_vec()).contains("RCPT-A"));
    }

    /// A borrowing callback that returns a Promise has broken the contract. It
    /// is revoked before the shared buffer is written again, so the window it
    /// kept is still its own.
    #[test]
    fn a_borrowing_callback_that_returns_a_promise_is_revoked() {
        let channel = channel(
            None,
            Some(js_sys::Function::new_no_args("return Promise.resolve()")),
        );

        let first = deliver(&channel, "RCPT-A").unchecked_into::<js_sys::Uint8Array>();
        assert_eq!(channel.buffer(), BatchBuffer::Owned, "the borrow survived");

        let bytes = first.to_vec();
        deliver(&channel, "RCPT-B");
        assert_eq!(first.to_vec(), bytes, "the retained batch was rewritten");
    }

    /// The dangerous shape is the callback that only goes async down one of its
    /// branches: a contract check that ran once would clear it and then miss
    /// the branch that breaks it.
    #[test]
    fn a_borrowing_callback_that_turns_async_later_is_revoked_then() {
        let channel = channel(
            None,
            Some(conditionally_async_callback(
                2,
                js_sys::Promise::resolve(&JsValue::UNDEFINED).into(),
            )),
        );

        deliver(&channel, "RCPT-A");
        assert_eq!(
            channel.buffer(),
            BatchBuffer::Borrowed,
            "a synchronous return revoked the borrow"
        );

        let second = deliver(&channel, "RCPT-B").unchecked_into::<js_sys::Uint8Array>();
        assert_eq!(channel.buffer(), BatchBuffer::Owned, "the borrow survived");

        let bytes = second.to_vec();
        deliver(&channel, "RCPT-C");
        assert_eq!(second.to_vec(), bytes, "the retained batch was rewritten");
    }

    /// `instanceof Promise` is realm-local and blind to a bare thenable, and
    /// both defer the host's work exactly the way the borrow forbids.
    #[test]
    fn a_borrowing_callback_that_returns_a_bare_thenable_is_revoked() {
        let thenable = js_sys::Object::new();
        js_sys::Reflect::set(
            &thenable,
            &"then".into(),
            &js_sys::Function::new_no_args(""),
        )
        .expect("set then");
        let channel = channel(None, Some(conditionally_async_callback(1, thenable.into())));

        deliver(&channel, "RCPT-A");
        assert_eq!(channel.buffer(), BatchBuffer::Owned, "the borrow survived");
    }

    /// A `void` callback that hands back a promise decodes later, in an order
    /// the writer cannot see. TypeScript allows it — an `async` method
    /// satisfies a `void` signature — so the tables have to notice, whether or
    /// not the callback borrows. Without this the message path returns another
    /// batch's chat and push name, silently.
    #[test]
    fn a_batch_callback_that_defers_gives_up_the_cross_batch_tables() {
        crate::wire_batch::reset_packed_tables();

        note_batch_deferred("message", &Ok(JsValue::UNDEFINED));
        assert!(
            !crate::wire_batch::packed_tables_revoked(),
            "a conforming callback gave up the tables"
        );

        // A throw is the caller's business — the batch may not have been read
        // at all, which is a roll, not a permanent revocation.
        note_batch_deferred("message", &Err(JsValue::from_str("boom")));
        assert!(!crate::wire_batch::packed_tables_revoked());

        // Bare thenable, not `instanceof Promise`: an `async` method satisfies
        // a `void` signature in TypeScript, and so does anything with a `then`.
        let thenable = js_sys::Object::new();
        js_sys::Reflect::set(
            &thenable,
            &"then".into(),
            &js_sys::Function::new_no_args(""),
        )
        .expect("set then");
        note_batch_deferred("message", &Ok(thenable.into()));
        assert!(crate::wire_batch::packed_tables_revoked());

        crate::wire_batch::reset_packed_tables();
        MessageWireBatch::with_encoder(|encoder| *encoder = MessageWireBatch::default());
    }

    /// A callback that throws has not finished with its window either, and the
    /// dispatch loop logs the throw and carries on.
    #[test]
    fn a_borrowing_callback_that_throws_is_revoked() {
        let channel = channel(
            None,
            Some(js_sys::Function::new_no_args("throw new Error('boom')")),
        );

        let batch = cross_receipt_batch("RCPT-A", channel.buffer());
        let held = batch.clone().unchecked_into::<js_sys::Uint8Array>();
        channel
            .call(&JsValue::NULL, ReceiptWireBatch::KIND, &batch)
            .expect_err("the callback threw");
        assert_eq!(channel.buffer(), BatchBuffer::Owned, "the borrow survived");

        let bytes = held.to_vec();
        let next = cross_receipt_batch("RCPT-B", channel.buffer());
        let _ = channel.call(&JsValue::NULL, ReceiptWireBatch::KIND, &next);
        assert_eq!(held.to_vec(), bytes, "the retained batch was rewritten");
    }

    /// One buffer serves every packed kind and every client, so containment has
    /// to reach as far: a server-ack batch must not rewrite the window a
    /// revoked receipt callback kept.
    #[test]
    fn revoking_one_kind_stops_the_other_borrowing_too() {
        let receipts = channel(
            None,
            Some(js_sys::Function::new_no_args("return Promise.resolve()")),
        );
        let acks = sibling_channel(js_sys::Function::new_no_args(""));
        assert_eq!(acks.buffer(), BatchBuffer::Borrowed);

        let held = deliver(&receipts, "RCPT-A").unchecked_into::<js_sys::Uint8Array>();
        let bytes = held.to_vec();
        assert_eq!(
            acks.buffer(),
            BatchBuffer::Owned,
            "the sibling kept borrowing the buffer the revoked window is in"
        );

        deliver(&acks, "ACK-B");
        assert_eq!(held.to_vec(), bytes, "the retained batch was rewritten");
    }
}

/// Ordering, negotiation and coalescing behavior of the consumer loop, driven
/// end to end: synthetic events in, recorded host callbacks out.
#[cfg(test)]
mod event_delivery_tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_test::wasm_bindgen_test as test;
    use whatsapp_rust::wacore::types::events::{
        BatchOrigin, Connected, InboundMessage, MessageBatch, Receipt, ServerAck,
    };
    use whatsapp_rust::wacore::types::message::MessageInfo;
    use whatsapp_rust::wacore::types::presence::ReceiptType;
    use whatsapp_rust::waproto::whatsapp::Message;

    #[test]
    async fn reachout_typed_and_raw_events_each_cross_once_without_normalization() {
        use whatsapp_rust::wacore::types::events::{
            ChannelEventHandler, CoreEventBus, EventInterest, EventKind, MexNotification,
            ReachoutTimelock, ReachoutTimelockUpdate,
        };
        let bus = CoreEventBus::new();
        let (handler, rx) = ChannelEventHandler::new();
        let subscription = bus.subscribe_handler(handler.clone());
        assert!(subscription.update_interest(EventInterest::of(&[
            EventKind::ReachoutTimelockUpdate,
            EventKind::MexNotification,
        ])));
        let state: ReachoutTimelock = serde_json::from_value(serde_json::json!({
            "enforcement_type": "future-policy", "is_active": false,
            "time_enforcement_ends": "18446744073709551615",
        }))
        .unwrap();
        let payload = serde_json::json!({"notify": {"opaque": [false, null, "future"]}});
        bus.dispatch(Event::ReachoutTimelockUpdate(
            ReachoutTimelockUpdate::builder()
                .state(state)
                .stanza_id("synthetic".into())
                .offline("future-marker".into())
                .build(),
        ));
        bus.dispatch(Event::MexNotification(
            MexNotification::builder()
                .op_name("NotificationUserReachoutTimelockUpdate".into())
                .payload(payload.clone())
                .build(),
        ));
        assert_eq!(handler.stats().enqueued, 2);
        rx.close();

        let seen = Rc::new(RefCell::new(Vec::<JsValue>::new()));
        let sink = seen.clone();
        let callback = Closure::wrap(Box::new(move |event: JsValue| {
            sink.borrow_mut().push(event);
        }) as Box<dyn FnMut(JsValue)>);
        let object = js_sys::Object::new();
        js_sys::Reflect::set(&object, &EVENT_CALLBACK_METHOD.into(), callback.as_ref()).unwrap();
        let callbacks = JsEventCallbacks::from_js(object.into()).unwrap();
        run_event_consumer(&callbacks, rx).await;
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        let get = |value: &JsValue, key: &str| js_sys::Reflect::get(value, &key.into()).unwrap();
        assert_eq!(
            get(&seen[0], "type").as_string().as_deref(),
            Some("reachout_timelock_update")
        );
        let data = get(&seen[0], "data");
        let state = get(&data, "state");
        assert_eq!(
            get(&state, "enforcement_type").as_string().as_deref(),
            Some("future-policy")
        );
        assert_eq!(get(&state, "is_active").as_bool(), Some(false));
        assert_eq!(
            get(&state, "time_enforcement_ends").as_string().as_deref(),
            Some("18446744073709551615")
        );
        assert!(get(&data, "from").is_undefined());
        assert_eq!(
            get(&data, "offline").as_string().as_deref(),
            Some("future-marker")
        );
        assert_eq!(
            get(&seen[1], "type").as_string().as_deref(),
            Some("mex_notification")
        );
        let raw = get(&get(&seen[1], "data"), "payload");
        assert_eq!(
            serde_wasm_bindgen::from_value::<serde_json::Value>(raw).unwrap(),
            payload
        );
        let absent = event_to_js(&Event::ReachoutTimelockUpdate(
            ReachoutTimelockUpdate::builder()
                .state(ReachoutTimelock::default())
                .build(),
        ))
        .unwrap();
        let state = get(&get(&absent, "data"), "state");
        for key in ["enforcement_type", "is_active", "time_enforcement_ends"] {
            assert!(get(&state, key).is_undefined(), "invented {key}");
        }
    }

    #[cfg(feature = "client-groups")]
    #[test]
    fn missing_group_subject_stays_absent_and_count_is_not_roster_length() {
        let mut metadata =
            whatsapp_rust::features::GroupMetadata::new("120363000000000000@g.us".parse().unwrap());
        metadata.participant_count = Some(300);
        let value =
            serde_json::to_value(crate::result_types::project_group_metadata(&metadata)).unwrap();
        assert!(value.get("subject").is_none());
        assert_eq!(value["participantCount"], 300.0);
        assert_eq!(value["participants"], serde_json::json!([]));
        assert!(value.get("size").is_none());
    }

    /// One observed host callback: the method name and the bytes it received.
    type Calls = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

    fn record(object: &js_sys::Object, method: &str, calls: &Calls) {
        let calls = calls.clone();
        let name = method.to_owned();
        let closure = Closure::wrap(Box::new(move |batch: JsValue| {
            // A host callback may re-enter the bridge, so the shared encoders
            // have to be empty here too, not only at the suspension points.
            debug_assert_encoders_empty();
            let bytes = batch
                .dyn_ref::<js_sys::Uint8Array>()
                .map(js_sys::Uint8Array::to_vec)
                .unwrap_or_default();
            calls.borrow_mut().push((name.clone(), bytes));
        }) as Box<dyn FnMut(JsValue)>);
        js_sys::Reflect::set(object, &method.into(), &closure.into_js_value())
            .expect("the callback object accepts a method");
    }

    /// Run the consumer loop over `events` against a host declaring `methods`,
    /// and return what it observed. Closing the channel ends the loop.
    async fn drive(methods: &[&str], events: Vec<Event>) -> Vec<(String, Vec<u8>)> {
        let object = js_sys::Object::new();
        let calls: Calls = Rc::new(RefCell::new(Vec::new()));
        for method in methods {
            record(&object, method, &calls);
        }
        drive_object(&object, events).await;
        calls.borrow().clone()
    }

    /// Run the consumer loop over `events` against an already built host.
    pub(super) async fn drive_object(object: &js_sys::Object, events: Vec<Event>) {
        let callbacks =
            JsEventCallbacks::from_js(object.clone().into()).expect("the host shape parses");
        let (tx, rx) = async_channel::bounded::<Arc<Event>>(EVENT_CHANNEL_CAPACITY);
        for event in events {
            tx.try_send(Arc::new(event)).expect("the channel accepts");
        }
        tx.close();
        run_event_consumer(&callbacks, rx).await;
    }

    const LEGACY_HOST: &[&str] = &[
        EVENT_CALLBACK_METHOD,
        MESSAGE_BATCH_CALLBACK_METHOD,
        RECEIPT_BATCH_CALLBACK_METHOD,
        SERVER_ACK_BATCH_CALLBACK_METHOD,
    ];
    const ENVELOPE_HOST: &[&str] = &[
        EVENT_CALLBACK_METHOD,
        MESSAGE_BATCH_CALLBACK_METHOD,
        RECEIPT_BATCH_CALLBACK_METHOD,
        SERVER_ACK_BATCH_CALLBACK_METHOD,
        EVENT_BATCH_CALLBACK_METHOD,
    ];

    fn message(id: &str) -> Event {
        let mut info = MessageInfo::default();
        info.source.chat = "5511999@s.whatsapp.net".parse().expect("valid chat jid");
        info.source.sender = "5511999:9@s.whatsapp.net"
            .parse()
            .expect("valid sender jid");
        info.id = id.into();
        info.push_name = "Peer".into();
        let inbound = InboundMessage::builder()
            .message(Arc::new(Message::default()))
            .info(Arc::new(info))
            .build();
        Event::Messages(
            MessageBatch::builder()
                .messages(Arc::from(vec![inbound]))
                .origin(BatchOrigin::Live)
                .build(),
        )
    }

    fn receipt(id: &str) -> Event {
        let source = whatsapp_rust::wacore::types::message::MessageSource {
            chat: "5511999@s.whatsapp.net".parse().expect("valid chat jid"),
            sender: "5511999@s.whatsapp.net".parse().expect("valid sender jid"),
            ..Default::default()
        };
        Event::Receipt(
            Receipt::builder()
                .source(source)
                .message_ids(vec![id.into()])
                .timestamp(wacore::Timestamp::from_secs(1).expect("valid timestamp"))
                .r#type(ReceiptType::Delivered)
                .offline(false)
                .build(),
        )
    }

    fn ack(id: &str) -> Event {
        Event::ServerAck(ServerAck::builder().id(id.to_owned()).build())
    }

    fn connected() -> Event {
        Event::Connected(Connected::builder().build())
    }

    /// Ids travel as raw UTF-8 in every packed layout, so a batch's payload
    /// names the events it carries without decoding the layout here.
    fn carries(bytes: &[u8], id: &str) -> bool {
        String::from_utf8_lossy(bytes).contains(id)
    }

    fn names(calls: &[(String, Vec<u8>)]) -> Vec<&str> {
        calls.iter().map(|(name, _)| name.as_str()).collect()
    }

    /// Split an envelope the way `decodeEventWireEnvelope` does.
    fn segments(envelope: &[u8]) -> Vec<(u32, Vec<u8>)> {
        let u32_at = |at: usize| u32::from_le_bytes(envelope[at..at + 4].try_into().expect("4"));
        let count = u32_at(0) as usize;
        let mut out = Vec::with_capacity(count);
        let mut at = 8;
        for _ in 0..count {
            let kind = u32_at(at);
            let length = u32_at(at + 4) as usize;
            at += 8;
            out.push((kind, envelope[at..at + length].to_vec()));
            at = (at + length).next_multiple_of(8);
        }
        out
    }

    /// Happy path, legacy arm: the three batches a message turn produces still
    /// arrive one per crossing, in order.
    #[test]
    async fn a_host_without_the_envelope_keeps_one_batch_per_kind() {
        let calls = drive(LEGACY_HOST, vec![message("M1"), receipt("R1"), ack("A1")]).await;
        assert_eq!(
            names(&calls),
            [
                MESSAGE_BATCH_CALLBACK_METHOD,
                RECEIPT_BATCH_CALLBACK_METHOD,
                SERVER_ACK_BATCH_CALLBACK_METHOD
            ]
        );
        for (call, id) in calls.iter().zip(["M1", "R1", "A1"]) {
            assert!(carries(&call.1, id), "{} lost {id}", call.0);
        }
    }

    /// Happy path, new arm: the same turn costs one crossing, and each segment
    /// is byte for byte the batch the legacy arm received.
    #[test]
    async fn an_envelope_host_receives_the_same_batches_in_one_crossing() {
        let events = || vec![message("M1"), receipt("R1"), ack("A1")];
        let legacy = drive(LEGACY_HOST, events()).await;
        let coalesced = drive(ENVELOPE_HOST, events()).await;

        assert_eq!(names(&coalesced), [EVENT_BATCH_CALLBACK_METHOD]);
        let segments = segments(&coalesced[0].1);
        assert_eq!(
            segments.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [
                EVENT_SEGMENT_KIND_MESSAGE,
                EVENT_SEGMENT_KIND_RECEIPT,
                EVENT_SEGMENT_KIND_SERVER_ACK
            ]
        );
        for (segment, batch) in segments.iter().zip(legacy.iter()) {
            assert_eq!(segment.1, batch.1, "{} segment diverged", batch.0);
        }
    }

    /// The test the change stands on: a run where the batched kinds interleave
    /// with an event that is not batched at all must reach the host in exactly
    /// the order the events were dispatched.
    #[test]
    async fn coalescing_preserves_the_observed_order() {
        let events = vec![
            message("M1"),
            receipt("R1"),
            connected(),
            ack("A1"),
            message("M2"),
            receipt("R2"),
        ];
        let expected = ["M1", "R1", "connected", "A1", "M2", "R2"];

        for host in [LEGACY_HOST, ENVELOPE_HOST] {
            let calls = drive(host, events.clone()).await;
            let mut observed = Vec::new();
            for (name, bytes) in &calls {
                if name == EVENT_CALLBACK_METHOD {
                    observed.push("connected");
                    continue;
                }
                let batches: Vec<Vec<u8>> = if name == EVENT_BATCH_CALLBACK_METHOD {
                    segments(bytes).into_iter().map(|(_, b)| b).collect()
                } else {
                    vec![bytes.clone()]
                };
                for batch in batches {
                    let id = expected
                        .iter()
                        .find(|id| carries(&batch, id))
                        .expect("every batch names its event");
                    observed.push(id);
                }
            }
            assert_eq!(observed, expected, "order changed for a host");
        }
    }

    /// Negotiation: a host that declares the envelope but not every packed
    /// callback still gets every event, through the path it did declare.
    #[test]
    async fn a_partially_declared_host_loses_no_event() {
        let calls = drive(
            &[
                EVENT_CALLBACK_METHOD,
                MESSAGE_BATCH_CALLBACK_METHOD,
                EVENT_BATCH_CALLBACK_METHOD,
            ],
            vec![message("M1"), receipt("R1"), ack("A1")],
        )
        .await;
        assert_eq!(
            names(&calls),
            [
                MESSAGE_BATCH_CALLBACK_METHOD,
                EVENT_CALLBACK_METHOD,
                EVENT_CALLBACK_METHOD
            ],
            "undeclared kinds fall back to the single-event path"
        );
        assert!(carries(&calls[0].1, "M1"));
    }

    /// Degraded path: with nothing to coalesce, a batch crosses as the bare
    /// per-kind buffer it always was, so the envelope only ever appears when it
    /// saved a crossing.
    #[test]
    async fn a_lone_batch_still_crosses_through_its_own_callback() {
        let calls = drive(ENVELOPE_HOST, vec![receipt("R1")]).await;
        assert_eq!(names(&calls), [RECEIPT_BATCH_CALLBACK_METHOD]);
        assert!(carries(&calls[0].1, "R1"));
    }

    /// The borrow opt-in and the envelope compose. A lone batch still crosses in
    /// the shared buffer its own kind negotiated; a coalesced run gets a buffer
    /// of its own, because an envelope may carry a message segment whose decode
    /// returns views over it.
    #[test]
    async fn coalescing_keeps_a_lone_batch_borrowing_and_the_envelope_owned() {
        crate::wire_batch::reset_borrowed_batches();
        let held: Rc<RefCell<Vec<(String, js_sys::Uint8Array)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let object = js_sys::Object::new();
        for method in [
            EVENT_CALLBACK_METHOD,
            MESSAGE_BATCH_CALLBACK_METHOD,
            RECEIPT_BATCH_BORROWED_CALLBACK_METHOD,
            EVENT_BATCH_CALLBACK_METHOD,
        ] {
            let held = held.clone();
            let name = method.to_owned();
            let closure = Closure::wrap(Box::new(move |batch: js_sys::Uint8Array| {
                held.borrow_mut().push((name.clone(), batch));
            }) as Box<dyn FnMut(js_sys::Uint8Array)>);
            js_sys::Reflect::set(&object, &method.into(), &closure.into_js_value())
                .expect("the callback object accepts a method");
        }

        drive_object(&object, vec![receipt("RCPT-1")]).await;
        drive_object(&object, vec![message("MSG-1"), receipt("RCPT-2")]).await;
        let held = held.borrow().clone();
        assert_eq!(
            held.iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                RECEIPT_BATCH_BORROWED_CALLBACK_METHOD,
                EVENT_BATCH_CALLBACK_METHOD
            ]
        );
        let borrowed = held[0].1.to_vec();
        let envelope = held[1].1.to_vec();

        // One more borrowed batch of the same shape rewrites the shared buffer.
        drive_object(&object, vec![receipt("RCPT-3")]).await;
        assert_ne!(
            held[0].1.to_vec(),
            borrowed,
            "the lone batch did not come out of the shared buffer"
        );
        assert_eq!(
            held[1].1.to_vec(),
            envelope,
            "the envelope was rewritten by a later batch"
        );
    }

    /// The boundary's event ceiling bounds a whole crossing, not one segment of
    /// it: a mixed run must split across envelopes rather than hand the host a
    /// callback carrying more events than a single batch ever did.
    #[test]
    async fn an_envelope_never_carries_more_events_than_the_ceiling() {
        // Runs that each fit under the ceiling but together pass it.
        let mut events = Vec::new();
        for i in 0..EVENT_BATCH_CAPACITY - 1 {
            events.push(receipt(&format!("R{i}-")));
        }
        for i in 0..EVENT_BATCH_CAPACITY - 1 {
            events.push(ack(&format!("A{i}-")));
        }
        let total = events.len();
        let calls = drive(ENVELOPE_HOST, events).await;

        // Every packed layout opens with its record count as a u32.
        let records =
            |batch: &[u8]| u32::from_le_bytes(batch[..4].try_into().expect("4 bytes")) as usize;
        let mut delivered = 0;
        for (name, bytes) in &calls {
            let carried: usize = if name == EVENT_BATCH_CALLBACK_METHOD {
                segments(bytes).iter().map(|(_, b)| records(b)).sum()
            } else {
                records(bytes)
            };
            assert!(
                carried <= EVENT_BATCH_CAPACITY,
                "{name} carried {carried} events"
            );
            delivered += carried;
        }
        assert_eq!(delivered, total, "the run lost or duplicated an event");
    }

    /// Degraded path: a run past the boundary ceiling crosses in several
    /// pieces, and every event appears exactly once across them.
    #[test]
    async fn a_run_past_the_boundary_ceiling_splits_without_loss_or_duplication() {
        let total = EVENT_BATCH_CAPACITY * 2 + 3;
        let events: Vec<Event> = (0..total).map(|i| receipt(&format!("R{i}-"))).collect();
        let calls = drive(ENVELOPE_HOST, events).await;
        assert!(calls.len() > 1, "the run should not cross as one batch");

        for i in 0..total {
            let id = format!("R{i}-");
            let seen = calls
                .iter()
                .filter(|(_, bytes)| carries(bytes, &id))
                .count();
            assert_eq!(seen, 1, "{id} crossed {seen} times");
        }
    }
}

/// One test per event this bridge dispatches out of the core's `Event`, driven
/// end to end: a synthetic core event in, the `onEvent` payload the host
/// received out.
#[cfg(test)]
mod dispatched_event_tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_test::wasm_bindgen_test as test;
    use whatsapp_rust::Timestamp;
    use whatsapp_rust::wacore::pair_code::PairCodeRejection;
    use whatsapp_rust::wacore::scheduled::ScheduledRevealKey;
    use whatsapp_rust::wacore::types::events::{
        AppStateSyncFailed, ArchiveUpdate, BusinessAgent, CallLogSync, ChatAssignmentUpdate,
        ClientExpirationChanged, ContactRemoved, ContactUpdate, DecryptFailMode,
        DeviceAgentUpdate, DisableLinkPreviewsUpdate, LockChatUpdate,
        FullHistorySyncOnDemandResponse, MessageLabelAssociationUpdate, MuteUpdate,
        ChatThemeUpdate, NoteEditUpdate, OwnUsernameInfo, OwnUsernameUpdate, PairingCodeError,
        PairingQrCodesExhausted, PinUpdate, QuickReplyUpdate, ScheduledMessagePosted,
        ScheduledMessageRevealed, UnavailableType, UndecryptableMessage, UsernameDelete,
        UsernameSet,
    };
    use whatsapp_rust::wacore::types::message::{
        EncMediaType, MessageInfo, PollType, StanzaMessageType,
    };
    use whatsapp_rust::waproto::whatsapp::sync_action_value::{
        ArchiveChatAction, ContactAction, LabelAssociationAction, LockChatAction, MuteAction,
        NoteEditAction, PinAction, PrivacySettingDisableLinkPreviewsAction, QuickReplyAction,
        SyncActionMessage, SyncActionMessageRange,
    };
    use whatsapp_rust::waproto::whatsapp::message::peer_data_operation_request_response_message::peer_data_operation_result::FullHistorySyncOnDemandResponseCode;
    use whatsapp_rust::waproto::whatsapp::{CallLogRecord, MessageKey};

    /// The `{ type, data }` pairs an `onEvent` host was handed.
    type Seen = Rc<RefCell<Vec<(String, JsValue)>>>;

    /// Records the whole `{ type, data }`, not the packed bytes
    /// `event_delivery_tests` reads — these events have no packed form.
    fn host(seen: &Seen) -> js_sys::Object {
        let object = js_sys::Object::new();
        let seen = seen.clone();
        let closure = Closure::wrap(Box::new(move |event: JsValue| {
            let name = field(&event, "type").as_string().expect("type is a string");
            seen.borrow_mut().push((name, field(&event, "data")));
        }) as Box<dyn FnMut(JsValue)>);
        js_sys::Reflect::set(
            &object,
            &EVENT_CALLBACK_METHOD.into(),
            &closure.into_js_value(),
        )
        .expect("the host accepts onEvent");
        object
    }

    /// Run one event through the consumer loop and return what `onEvent` saw.
    async fn deliver(event: Event) -> (String, JsValue) {
        let seen: Seen = Rc::new(RefCell::new(Vec::new()));
        super::event_delivery_tests::drive_object(&host(&seen), vec![event]).await;
        let seen = seen.borrow();
        assert_eq!(seen.len(), 1, "the host was not handed exactly one event");
        seen[0].clone()
    }

    fn field(data: &JsValue, key: &str) -> JsValue {
        js_sys::Reflect::get(data, &key.into()).expect("the key reads")
    }

    fn strings(value: &JsValue) -> Vec<String> {
        js_sys::Array::from(value)
            .iter()
            .map(|entry| entry.as_string().expect("an array of strings"))
            .collect()
    }

    fn jid(raw: &str) -> Jid {
        raw.parse().expect("valid jid")
    }

    fn timestamp() -> Timestamp {
        Timestamp::from_secs(1_700_000_000).expect("valid timestamp")
    }

    /// Pin the dispatched Serde array representation used by generated key types.
    #[test]
    async fn identity_change_keys_preserve_array_values_and_omission() {
        use wacore::types::events::IdentityChange;
        for present in [false, true] {
            let event = if present {
                IdentityChange::builder()
                    .user(jid("100@s.whatsapp.net"))
                    .implicit(true)
                    .previous_identity_key([11; 32])
                    .current_identity_key([22; 32])
                    .build()
            } else {
                IdentityChange::builder()
                    .user(jid("100@s.whatsapp.net"))
                    .implicit(false)
                    .build()
            };
            let (name, data) = deliver(Event::IdentityChange(event)).await;
            assert_eq!(name, "identity_change");
            for (key, byte) in [("previous_identity_key", 11), ("current_identity_key", 22)] {
                if present {
                    let value = field(&data, key);
                    assert!(js_sys::Array::is_array(&value));
                    let bytes: Vec<u8> = serde_wasm_bindgen::from_value(value).unwrap();
                    assert_eq!(bytes, vec![byte; 32]);
                } else {
                    assert!(!js_sys::Reflect::has(&data, &key.into()).unwrap());
                }
            }
        }
    }

    #[test]
    async fn chat_presence_transports_the_core_activity_without_legacy_media_fields() {
        use wacore::types::events::ChatPresenceUpdate;
        use wacore::types::presence::ChatActivity;
        for (activity, expected) in [
            (ChatActivity::Typing, "typing"),
            (ChatActivity::RecordingAudio, "recording_audio"),
            (ChatActivity::Idle, "idle"),
        ] {
            let source = wacore::types::message::MessageSource {
                chat: jid("100@s.whatsapp.net"),
                sender: jid("101@s.whatsapp.net"),
                ..Default::default()
            };
            let (name, data) = deliver(Event::ChatPresence(
                ChatPresenceUpdate::builder()
                    .source(source)
                    .state(activity)
                    .build(),
            ))
            .await;
            assert_eq!(name, "chat_presence");
            assert_eq!(field(&data, "state").as_string().as_deref(), Some(expected));
            assert!(!js_sys::Reflect::has(&data, &"media".into()).unwrap());
        }
    }

    #[test]
    async fn label_sublist_event_preserves_unknown_ids_zero_and_absent_action_time() {
        use wacore::types::events::{LabelSublistChange, LabelSublistUpdate};
        for (change, time) in [
            (LabelSublistChange::Upsert { sub_list_id: 0 }, None),
            (LabelSublistChange::Remove, Some(Timestamp::UNIX_EPOCH)),
        ] {
            let update = LabelSublistUpdate::builder()
                .predefined_id(-123)
                .chat_jid(jid("100@lid"))
                .change(change)
                .maybe_action_timestamp(time)
                .from_full_sync(false)
                .build();
            let (name, data) = deliver(Event::LabelSublistUpdate(update)).await;
            assert_eq!(name, "label_sublist_update");
            assert_eq!(field(&data, "predefined_id").as_f64(), Some(-123.0));
            assert_eq!(
                field(&field(&data, "chat_jid"), "server")
                    .as_string()
                    .as_deref(),
                Some("lid")
            );
            match change {
                LabelSublistChange::Upsert { .. } => {
                    assert_eq!(
                        field(&field(&field(&data, "change"), "Upsert"), "sub_list_id").as_f64(),
                        Some(0.0)
                    );
                    assert!(field(&data, "action_timestamp").is_undefined());
                }
                LabelSublistChange::Remove => {
                    assert_eq!(
                        field(&data, "change").as_string().as_deref(),
                        Some("Remove")
                    );
                    assert_eq!(field(&data, "action_timestamp").as_f64(), Some(0.0));
                }
                _ => unreachable!(),
            }
        }
    }

    /// Load-bearing since #1291: the core announces the connection and reports
    /// what the critical sync left behind here.
    #[test]
    async fn an_app_state_sync_failed_carries_all_four_fields() {
        let (name, data) = deliver(Event::AppStateSyncFailed(
            AppStateSyncFailed::builder()
                .fatal(vec!["critical_block".to_owned()])
                .retryable(vec!["regular_high".to_owned()])
                .skipped(vec!["regular_low".to_owned()])
                .connected(true)
                .build(),
        ))
        .await;

        assert_eq!(name, "app_state_sync_failed");
        assert_eq!(strings(&field(&data, "fatal")), ["critical_block"]);
        assert_eq!(strings(&field(&data, "retryable")), ["regular_high"]);
        assert_eq!(strings(&field(&data, "skipped")), ["regular_low"]);
        assert_eq!(field(&data, "connected").as_bool(), Some(true));
    }

    #[test]
    async fn a_contact_removed_carries_the_contact_that_is_gone() {
        let (name, data) = deliver(Event::ContactRemoved(
            ContactRemoved::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "contact_removed");
        assert_eq!(
            field(&field(&data, "jid"), "user").as_string().as_deref(),
            Some("5511999")
        );
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(false));
        assert_eq!(
            field(&data, "timestamp").as_f64(),
            Some(1_700_000_000_000.0)
        );
    }

    #[test]
    async fn unarchive_setting_event_carries_the_core_flag_and_action() {
        use whatsapp_rust::wacore::types::events::UnarchiveChatsSettingUpdate;
        use whatsapp_rust::waproto::whatsapp::sync_action_value::UnarchiveChatsSetting;
        let (name, data) = deliver(Event::UnarchiveChatsSettingUpdate(
            UnarchiveChatsSettingUpdate::builder()
                .unarchive_chats(true)
                .timestamp(timestamp())
                .action(Box::new({
                    let mut setting = UnarchiveChatsSetting::default();
                    setting.unarchive_chats = Some(true);
                    setting
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;
        assert_eq!(name, "unarchive_chats_setting_update");
        assert_eq!(field(&data, "unarchive_chats").as_bool(), Some(true));
        assert_eq!(
            field(&field(&data, "action"), "unarchiveChats").as_bool(),
            Some(true)
        );
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(false));
    }

    #[test]
    async fn a_disable_link_previews_update_carries_the_setting_and_its_action() {
        let (name, data) = deliver(Event::DisableLinkPreviewsUpdate(
            DisableLinkPreviewsUpdate::builder()
                .previews_disabled(true)
                .timestamp(timestamp())
                .action(Box::new({
                    let mut action = PrivacySettingDisableLinkPreviewsAction::default();
                    action.is_previews_disabled = Some(true);
                    action
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "disable_link_previews_update");
        assert_eq!(field(&data, "previews_disabled").as_bool(), Some(true));
        assert_eq!(
            field(&field(&data, "action"), "isPreviewsDisabled").as_bool(),
            Some(true)
        );
    }

    /// The record is the whole event: a call placed on the phone puts nothing on
    /// this socket, so no other event can see it.
    #[test]
    async fn a_call_log_sync_carries_the_record_and_who_placed_the_call() {
        let (name, data) = deliver(Event::CallLogSync(
            CallLogSync::builder()
                .call_creator_jid(jid("5511999@s.whatsapp.net"))
                .call_id("CALL-1".to_owned())
                .from_me(true)
                .timestamp(timestamp())
                .record(Box::new({
                    let mut __fixture = CallLogRecord::default();
                    __fixture.is_video = Some(true);
                    __fixture.start_time = Some(1_700_000_000);
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "call_log_sync");
        assert_eq!(
            field(&data, "call_id").as_string().as_deref(),
            Some("CALL-1")
        );
        assert_eq!(field(&data, "from_me").as_bool(), Some(true));
        assert_eq!(
            field(&field(&data, "call_creator_jid"), "user")
                .as_string()
                .as_deref(),
            Some("5511999")
        );
        let record = field(&data, "record");
        assert_eq!(field(&record, "isVideo").as_bool(), Some(true));
        assert_eq!(
            field(&field(&record, "startTime"), "low").as_f64(),
            Some(1_700_000_000.0)
        );
    }

    /// An unpin is `pinned: false`, and an unarchive is `archived: false`: the
    /// value carries the transition, so a proto default that the wire actually
    /// set has to survive the crossing rather than be skipped as a default.
    #[test]
    async fn a_mutation_that_undoes_something_keeps_its_explicit_false() {
        let (name, data) = deliver(Event::PinUpdate(
            PinUpdate::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = PinAction::default();
                    __fixture.pinned = Some(false);
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "pin_update");
        assert_eq!(
            field(&field(&data, "action"), "pinned").as_bool(),
            Some(false)
        );
    }

    /// A blank the wire supplied is not an absent field: `Some("")` is a name
    /// being cleared, and only a repeated field with no elements has no presence
    /// for protobuf to report.
    #[test]
    async fn a_mutation_keeps_a_blank_it_supplied_and_omits_what_it_never_set() {
        let (name, data) = deliver(Event::ContactUpdate(
            ContactUpdate::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = ContactAction::default();
                    __fixture.full_name = Some(String::new());
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "contact_update");
        let action = field(&data, "action");
        assert_eq!(field(&action, "fullName").as_string().as_deref(), Some(""));
        assert!(field(&action, "firstName").is_undefined());
    }

    /// A message range identifies the messages an action covers, and `fromMe`
    /// is half of a message's identity: a `false` the wire set has to survive
    /// the nesting, not just the mutation's own fields.
    #[test]
    async fn a_nested_message_keeps_the_presence_the_wire_gave_it() {
        let (name, data) = deliver(Event::ArchiveUpdate(
            ArchiveUpdate::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = ArchiveChatAction::default();
                    __fixture.archived = Some(true);
                    __fixture.message_range = Some({
                        let mut __fixture = SyncActionMessageRange::default();
                        __fixture.messages = vec![{
                            let mut __fixture = SyncActionMessage::default();
                            __fixture.key = Some({
                                let mut __fixture = MessageKey::default();
                                __fixture.id = Some("MSG-1".to_owned());
                                __fixture.from_me = Some(false);
                                __fixture
                            })
                            .into();
                            __fixture
                        }];
                        __fixture
                    })
                    .into();
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "archive_update");
        let messages = js_sys::Array::from(&field(
            &field(&field(&data, "action"), "messageRange"),
            "messages",
        ));
        let key = field(&messages.get(0), "key");
        assert_eq!(field(&key, "id").as_string().as_deref(), Some("MSG-1"));
        assert_eq!(field(&key, "fromMe").as_bool(), Some(false));
    }

    /// The events that already carried a proto mutation cross it in the same
    /// protobufjs shape, which is what their declarations have always named: a
    /// camelCase key, and the `Long` split for a 64-bit field.
    #[test]
    async fn an_already_exposed_action_crosses_in_the_shape_it_declares() {
        let (name, data) = deliver(Event::MuteUpdate(
            MuteUpdate::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = MuteAction::default();
                    __fixture.muted = Some(true);
                    __fixture.mute_end_timestamp = Some(1_700_000_000);
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "mute_update");
        let action = field(&data, "action");
        assert_eq!(field(&action, "muted").as_bool(), Some(true));
        let end = field(&action, "muteEndTimestamp");
        assert_eq!(field(&end, "low").as_f64(), Some(1_700_000_000.0));
        assert_eq!(field(&end, "high").as_f64(), Some(0.0));
        assert!(field(&action, "mute_end_timestamp").is_undefined());
    }

    /// Chat lock's "off" state is a Set carrying `locked: false`, so both
    /// directions arrive as the same event and the value is the transition.
    #[test]
    async fn a_lock_chat_update_carries_the_chat_and_its_locked_state() {
        let (name, data) = deliver(Event::LockChatUpdate(
            LockChatUpdate::builder()
                .jid(jid("5511999@s.whatsapp.net"))
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = LockChatAction::default();
                    __fixture.locked = Some(false);
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "lock_chat_update");
        assert_eq!(
            field(&field(&data, "jid"), "user").as_string().as_deref(),
            Some("5511999")
        );
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(false));
        assert_eq!(
            field(&field(&data, "action"), "locked").as_bool(),
            Some(false)
        );
    }

    #[test]
    async fn a_message_label_association_update_names_the_message_it_labelled() {
        let (name, data) = deliver(Event::MessageLabelAssociationUpdate(
            MessageLabelAssociationUpdate::builder()
                .label_id("7".to_owned())
                .chat_jid(jid("5511999@s.whatsapp.net"))
                .message_id("MSG-1".to_owned())
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = LabelAssociationAction::default();
                    __fixture.labeled = Some(true);
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "message_label_association_update");
        assert_eq!(field(&data, "label_id").as_string().as_deref(), Some("7"));
        assert_eq!(
            field(&data, "message_id").as_string().as_deref(),
            Some("MSG-1")
        );
        assert_eq!(
            field(&field(&data, "chat_jid"), "user")
                .as_string()
                .as_deref(),
            Some("5511999")
        );
        assert_eq!(
            field(&field(&data, "action"), "labeled").as_bool(),
            Some(true)
        );
    }

    #[test]
    async fn a_quick_reply_update_carries_the_shortcut_it_changed() {
        let (name, data) = deliver(Event::QuickReplyUpdate(
            QuickReplyUpdate::builder()
                .id("QR-1".to_owned())
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = QuickReplyAction::default();
                    __fixture.shortcut = Some("/hello".to_owned());
                    __fixture.deleted = Some(false);
                    __fixture
                }))
                .from_full_sync(true)
                .build(),
        ))
        .await;

        assert_eq!(name, "quick_reply_update");
        assert_eq!(field(&data, "id").as_string().as_deref(), Some("QR-1"));
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(true));
        let action = field(&data, "action");
        assert_eq!(
            field(&action, "shortcut").as_string().as_deref(),
            Some("/hello")
        );
        assert_eq!(field(&action, "deleted").as_bool(), Some(false));
        // A repeated field the mutation left unset has no presence to report,
        // so it stays absent rather than arriving as an empty array.
        assert!(field(&action, "keywords").is_undefined());
        assert!(field(&action, "associatedLabelIds").is_undefined());
    }

    #[test]
    async fn a_chat_theme_update_carries_the_theme_and_omits_absent_halves() {
        use whatsapp_rust::wacore::types::chat_theme::ChatTheme;

        let (name, data) = deliver(Event::ChatThemeUpdate(Box::new(
            ChatThemeUpdate::builder()
                .chat(jid("100@s.whatsapp.net"))
                .sender(jid("101@s.whatsapp.net"))
                .message_id("MSG-1".into())
                .timestamp(timestamp())
                .clear_theme(false)
                .maybe_theme(Some(ChatTheme::color_scheme("Royal-Blue@Tonal")))
                .is_from_me(false)
                .build(),
        )))
        .await;

        assert_eq!(name, "chat_theme_update");
        assert_eq!(
            field(&field(&data, "chat"), "user").as_string().as_deref(),
            Some("100")
        );
        assert_eq!(
            field(&data, "message_id").as_string().as_deref(),
            Some("MSG-1")
        );
        assert_eq!(field(&data, "timestamp").as_f64(), Some(1_700_000_000.0));
        assert_eq!(field(&data, "clear_theme").as_bool(), Some(false));
        assert_eq!(field(&data, "is_from_me").as_bool(), Some(false));
        let theme = field(&data, "theme");
        assert_eq!(
            field(&theme, "color_scheme_id").as_string().as_deref(),
            Some("Royal-Blue@Tonal")
        );
        assert!(field(&theme, "wallpaper").is_undefined());
        assert!(field(&data, "setting_timestamp_ms").is_undefined());
    }

    #[test]
    async fn a_note_edit_update_carries_the_note_action_in_proto_shape() {
        let (name, data) = deliver(Event::NoteEditUpdate(
            NoteEditUpdate::builder()
                .id("NOTE-1".to_owned())
                .timestamp(timestamp())
                .action(Box::new({
                    let mut __fixture = NoteEditAction::default();
                    __fixture.chat_jid = Some("100@s.whatsapp.net".to_owned());
                    __fixture.deleted = Some(true);
                    __fixture.unstructured_content = Some("remember this".to_owned());
                    __fixture
                }))
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "note_edit_update");
        assert_eq!(field(&data, "id").as_string().as_deref(), Some("NOTE-1"));
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(false));
        assert!(field(&data, "action_timestamp").is_undefined());
        let action = field(&data, "action");
        assert_eq!(
            field(&action, "chatJid").as_string().as_deref(),
            Some("100@s.whatsapp.net")
        );
        assert_eq!(field(&action, "deleted").as_bool(), Some(true));
        assert_eq!(
            field(&action, "unstructuredContent").as_string().as_deref(),
            Some("remember this")
        );
        assert!(field(&action, "createdAt").is_undefined());
    }

    #[test]
    async fn a_device_agent_update_carries_the_agent_and_omits_it_on_hard_removal() {
        let (name, data) = deliver(Event::DeviceAgentUpdate(
            DeviceAgentUpdate::builder()
                .agent_id("AGENT-1".to_owned())
                .agent(
                    BusinessAgent::builder()
                        .id("AGENT-1".to_owned())
                        .name("Support".to_owned())
                        .device_id(0)
                        .deleted(false)
                        .is_me(false)
                        .build(),
                )
                .from_full_sync(true)
                .build(),
        ))
        .await;

        assert_eq!(name, "device_agent_update");
        assert_eq!(
            field(&data, "agent_id").as_string().as_deref(),
            Some("AGENT-1")
        );
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(true));
        let agent = field(&data, "agent");
        assert_eq!(field(&agent, "id").as_string().as_deref(), Some("AGENT-1"));
        assert_eq!(
            field(&agent, "name").as_string().as_deref(),
            Some("Support")
        );
        assert_eq!(field(&agent, "device_id").as_f64(), Some(0.0));
        assert_eq!(field(&agent, "deleted").as_bool(), Some(false));
        assert_eq!(field(&agent, "is_me").as_bool(), Some(false));

        let (name, data) = deliver(Event::DeviceAgentUpdate(
            DeviceAgentUpdate::builder()
                .agent_id("AGENT-1".to_owned())
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "device_agent_update");
        assert!(field(&data, "agent").is_undefined());
    }

    #[test]
    async fn a_chat_assignment_update_carries_the_agent_and_omits_it_on_unassignment() {
        let (name, data) = deliver(Event::ChatAssignmentUpdate(
            ChatAssignmentUpdate::builder()
                .chat_jid(jid("100@s.whatsapp.net"))
                .agent_id("AGENT-1".to_owned())
                .from_full_sync(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "chat_assignment_update");
        assert_eq!(
            field(&field(&data, "chat_jid"), "user")
                .as_string()
                .as_deref(),
            Some("100")
        );
        assert_eq!(
            field(&data, "agent_id").as_string().as_deref(),
            Some("AGENT-1")
        );
        assert_eq!(field(&data, "from_full_sync").as_bool(), Some(false));

        let (name, data) = deliver(Event::ChatAssignmentUpdate(
            ChatAssignmentUpdate::builder()
                .chat_jid(jid("100@s.whatsapp.net"))
                .from_full_sync(true)
                .build(),
        ))
        .await;

        assert_eq!(name, "chat_assignment_update");
        assert!(field(&data, "agent_id").is_undefined());
    }

    #[test]
    async fn a_username_set_carries_the_new_username_and_omits_absent_stanza_fields() {
        let (name, data) = deliver(Event::UsernameSet(
            UsernameSet::builder()
                .lid(jid("100@lid"))
                .username("some.handle".to_owned())
                .build(),
        ))
        .await;

        assert_eq!(name, "username_set");
        assert_eq!(
            field(&field(&data, "lid"), "user").as_string().as_deref(),
            Some("100")
        );
        assert_eq!(
            field(&data, "username").as_string().as_deref(),
            Some("some.handle")
        );
        assert!(field(&data, "from").is_undefined());
        assert!(field(&data, "stanza_id").is_undefined());
        assert!(field(&data, "offline").is_undefined());
    }

    #[test]
    async fn a_username_delete_carries_the_display_name_and_omits_it_when_absent() {
        let (name, data) = deliver(Event::UsernameDelete(
            UsernameDelete::builder()
                .lid(jid("100@lid"))
                .display_name("Some Person".to_owned())
                .build(),
        ))
        .await;

        assert_eq!(name, "username_delete");
        assert_eq!(
            field(&field(&data, "lid"), "user").as_string().as_deref(),
            Some("100")
        );
        assert_eq!(
            field(&data, "display_name").as_string().as_deref(),
            Some("Some Person")
        );

        let (name, data) = deliver(Event::UsernameDelete(
            UsernameDelete::builder().lid(jid("100@lid")).build(),
        ))
        .await;

        assert_eq!(name, "username_delete");
        assert!(field(&data, "display_name").is_undefined());
    }

    #[test]
    async fn an_own_username_update_carries_the_settings_under_their_serde_names() {
        let (name, data) = deliver(Event::OwnUsernameUpdate(
            OwnUsernameUpdate::builder()
                .lid(jid("100@lid"))
                .info(
                    OwnUsernameInfo::builder()
                        .username("synthetic.self".to_owned())
                        .state("ACTIVE".to_owned())
                        .key("AB12CD".to_owned())
                        .context("REVOKED".to_owned())
                        .build(),
                )
                .build(),
        ))
        .await;

        assert_eq!(name, "own_username_update");
        assert_eq!(
            field(&field(&data, "lid"), "user").as_string().as_deref(),
            Some("100")
        );
        let info = field(&data, "info");
        assert_eq!(
            field(&info, "username").as_string().as_deref(),
            Some("synthetic.self")
        );
        assert_eq!(field(&info, "state").as_string().as_deref(), Some("ACTIVE"));
        assert!(
            !js_sys::Reflect::has(&info, &"pin".into()).unwrap(),
            "the lookup key stays off the passive event"
        );
        assert!(field(&info, "key").is_undefined());
        assert_eq!(
            field(&info, "context").as_string().as_deref(),
            Some("REVOKED")
        );
        assert!(field(&data, "from").is_undefined());

        let (name, data) = deliver(Event::OwnUsernameUpdate(
            OwnUsernameUpdate::builder().lid(jid("100@lid")).build(),
        ))
        .await;

        assert_eq!(name, "own_username_update");
        assert!(field(&data, "info").is_undefined());
    }

    #[test]
    async fn scheduled_message_notifications_keep_metadata_and_omit_the_reveal_key() {
        let (name, data) = deliver(Event::ScheduledMessageRevealed(Box::new(
            ScheduledMessageRevealed::builder()
                .reveal_key_id("schedule-1".into())
                .reveal_key(ScheduledRevealKey::from_bytes([7; 32]))
                .scheduled_at(1234)
                .build(),
        )))
        .await;
        assert_eq!(name, "scheduled_message_revealed");
        assert_eq!(
            field(&data, "reveal_key_id").as_string().as_deref(),
            Some("schedule-1")
        );
        assert_eq!(field(&data, "scheduled_at").as_f64(), Some(1234.0));
        assert!(field(&data, "chat").is_undefined());
        assert!(field(&data, "reveal_key").is_undefined());

        let (name, data) = deliver(Event::ScheduledMessagePosted(
            ScheduledMessagePosted::builder()
                .reveal_key_id("schedule-1".into())
                .status("FUTURE_STATUS".into())
                .build(),
        ))
        .await;
        assert_eq!(name, "scheduled_message_posted");
        assert_eq!(
            field(&data, "reveal_key_id").as_string().as_deref(),
            Some("schedule-1")
        );
        assert_eq!(
            field(&data, "status").as_string().as_deref(),
            Some("FUTURE_STATUS")
        );
    }

    #[test]
    async fn full_history_sync_response_preserves_the_request_and_response_code() {
        let (name, data) = deliver(Event::FullHistorySyncOnDemandResponse(
            FullHistorySyncOnDemandResponse::builder()
                .request_id("history-1".into())
                .response_code(FullHistorySyncOnDemandResponseCode::DECLINED_SHARING_HISTORY)
                .build(),
        ))
        .await;
        assert_eq!(name, "full_history_sync_on_demand_response");
        assert_eq!(
            field(&data, "request_id").as_string().as_deref(),
            Some("history-1")
        );
        assert_eq!(field(&data, "response_code").as_f64(), Some(2.0));
    }

    #[test]
    async fn a_pairing_qr_codes_exhausted_says_whether_the_socket_is_still_up() {
        let (name, data) = deliver(Event::PairingQrCodesExhausted(
            PairingQrCodesExhausted::builder()
                .disconnected(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "pairing_qr_codes_exhausted");
        assert_eq!(field(&data, "disconnected").as_bool(), Some(false));
    }

    /// `backoff` crosses as whole seconds, the same unit `qr` and `pairing_code`
    /// already cross their `timeout` in.
    #[test]
    async fn a_pairing_code_error_carries_the_rejection_and_its_backoff() {
        let (name, data) = deliver(Event::PairingCodeError(
            PairingCodeError::builder()
                .rejection(PairCodeRejection::RateOverlimit)
                .backoff(Duration::from_secs(60))
                .error("rate-overlimit".to_owned())
                .build(),
        ))
        .await;

        assert_eq!(name, "pairing_code_error");
        assert_eq!(field(&data, "rejection").as_f64(), Some(429.0));
        assert_eq!(field(&data, "backoff").as_f64(), Some(60.0));
        assert_eq!(
            field(&data, "error").as_string().as_deref(),
            Some("rate-overlimit")
        );
    }

    /// An absent `backoff` stays absent: the bridge does not invent a zero for a
    /// hint the server did not send.
    #[test]
    async fn a_pairing_code_error_without_a_backoff_omits_it() {
        let (_, data) = deliver(Event::PairingCodeError(
            PairingCodeError::builder()
                .error("no connection".to_owned())
                .build(),
        ))
        .await;

        assert!(field(&data, "backoff").is_undefined());
        assert!(field(&data, "rejection").is_undefined());
    }

    /// A deadline the consumer is the only one who can act on: the core keeps
    /// connecting until the server refuses, so this event is the whole notice.
    #[test]
    async fn a_client_expiration_changed_carries_the_deadline_and_the_build() {
        let (name, data) = deliver(Event::ClientExpirationChanged(
            ClientExpirationChanged::builder()
                .expires_at(1_763_000_000)
                .version((2, 3000, 1044659339))
                .withdrawn(false)
                .build(),
        ))
        .await;

        assert_eq!(name, "client_expiration_changed");
        assert_eq!(field(&data, "expires_at").as_f64(), Some(1_763_000_000.0));
        assert_eq!(field(&data, "withdrawn").as_bool(), Some(false));
        let version = js_sys::Array::from(&field(&data, "version"));
        assert_eq!(version.get(0).as_f64(), Some(2.0));
        assert_eq!(version.get(1).as_f64(), Some(3000.0));
        assert_eq!(version.get(2).as_f64(), Some(1_044_659_339.0));
    }

    /// A withdrawal retracts the deadline, so there is no date to cross. The
    /// key is absent rather than zero: a zero reads as 1970, which is a deadline
    /// already past.
    #[test]
    async fn a_withdrawn_client_expiration_omits_the_deadline() {
        let (_, data) = deliver(Event::ClientExpirationChanged(
            ClientExpirationChanged::builder()
                .version((2, 3000, 1044659339))
                .withdrawn(true)
                .build(),
        ))
        .await;

        assert!(field(&data, "expires_at").is_undefined());
        assert_eq!(field(&data, "withdrawn").as_bool(), Some(true));
    }

    /// `type` and `media_type` were `String` and are now the wire vocabularies
    /// the core models. The strings a consumer switched on are unchanged; what
    /// changed is that a value outside the set no longer reads as one of them.
    #[test]
    async fn an_undecryptable_message_carries_the_envelope_type_and_the_enc_mediatype() {
        let mut info = MessageInfo::default();
        info.source.chat = jid("120363000000000001@g.us");
        info.source.sender = jid("5511999:7@s.whatsapp.net");
        info.id = "3EB0C1D2E3F4".into();
        info.push_name = "Alice".into();
        info.timestamp = timestamp();
        info.r#type = Some(StanzaMessageType::Poll);
        info.media_type = Some(EncMediaType::Ptt);
        info.meta_info.get_or_insert_default().poll_type = Some(PollType::Vote);

        let (name, data) = deliver(Event::UndecryptableMessage(
            UndecryptableMessage::builder()
                .info(Arc::new(info))
                .is_unavailable(false)
                .unavailable_type(UnavailableType::Unknown)
                .decrypt_fail_mode(DecryptFailMode::Show)
                .build(),
        ))
        .await;

        assert_eq!(name, "undecryptable_message");
        let info = field(&data, "info");
        assert_eq!(field(&info, "type").as_string().as_deref(), Some("poll"));
        assert_eq!(
            field(&info, "media_type").as_string().as_deref(),
            Some("ptt")
        );
        assert_eq!(
            field(&field(&info, "meta_info"), "poll_type")
                .as_string()
                .as_deref(),
            Some("vote")
        );
    }

    /// Neither attribute is mandatory on the wire, and an absent one is now
    /// absent rather than `""` — the empty string was this bridge inventing a
    /// value for something the stanza never carried.
    #[test]
    async fn an_undecryptable_message_omits_an_envelope_type_the_stanza_did_not_carry() {
        let mut info = MessageInfo::default();
        info.source.chat = jid("5511999@s.whatsapp.net");
        info.source.sender = jid("5511999:7@s.whatsapp.net");
        info.id = "3EB0AAAABBBB".into();
        info.timestamp = timestamp();

        let (_, data) = deliver(Event::UndecryptableMessage(
            UndecryptableMessage::builder()
                .info(Arc::new(info))
                .is_unavailable(true)
                .unavailable_type(UnavailableType::ViewOnce)
                .decrypt_fail_mode(DecryptFailMode::Hide)
                .build(),
        ))
        .await;

        let info = field(&data, "info");
        assert!(field(&info, "type").is_undefined());
        assert!(field(&info, "media_type").is_undefined());
        // `meta_info` itself is absent now: the core boxes the `<meta>` and
        // `<reporting>` children and a stanza carrying neither crosses as no
        // value, not as an empty object to read `poll_type` off.
        assert!(field(&info, "meta_info").is_null_or_undefined());
        // The two enums the core rebuilt from the catalog keep their wire
        // spellings, which is the whole of what crosses here.
        assert_eq!(
            field(&data, "unavailable_type").as_string().as_deref(),
            Some("view_once")
        );
        assert_eq!(
            field(&data, "decrypt_fail_mode").as_string().as_deref(),
            Some("hide")
        );
    }
}

/// `Event` and `EventKind` are both `#[non_exhaustive]`, so no match here can be
/// exhaustive and the wildcard arm the core requires is what swallowed ten
/// variants. This measures the dispatch against the core's own list instead,
/// which `bun run gen:bridge-types` refreshes on every bump.
#[cfg(test)]
mod event_coverage_tests {
    use super::{DISPATCHED_EVENT_VARIANTS, UNDISPATCHED_EVENT_VARIANTS};
    use crate::generated_types::CORE_EVENT_VARIANTS;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn is_excluded(variant: &str) -> bool {
        UNDISPATCHED_EVENT_VARIANTS
            .iter()
            .any(|(name, _)| *name == variant)
    }

    #[test]
    fn every_core_event_is_dispatched_or_excluded_on_the_record() {
        let unaccounted: Vec<&&str> = CORE_EVENT_VARIANTS
            .iter()
            .filter(|variant| {
                !DISPATCHED_EVENT_VARIANTS.contains(*variant) && !is_excluded(variant)
            })
            .collect();

        assert!(
            unaccounted.is_empty(),
            "the core dispatches {unaccounted:?}, which this bridge neither converts nor \
             lists as deliberately undispatched. Add an entry to `bridge_events!` or to \
             `UNDISPATCHED_EVENT_VARIANTS` with the reason."
        );
    }

    /// A name the core dropped or renamed leaves an entry here matching nothing,
    /// which would go on passing the check above while covering no variant.
    #[test]
    fn nothing_is_listed_that_the_core_no_longer_declares() {
        let stale: Vec<&str> = DISPATCHED_EVENT_VARIANTS
            .iter()
            .chain(UNDISPATCHED_EVENT_VARIANTS.iter().map(|(name, _)| name))
            .filter(|variant| !CORE_EVENT_VARIANTS.contains(variant))
            .copied()
            .collect();

        assert!(
            stale.is_empty(),
            "{stale:?} name no variant of the core's `Event`"
        );
    }
}

#[cfg(test)]
mod generated_event_registration_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn generated_event_getters_preserve_order_and_strict_optional_errors() {
        let value=js_sys::eval(r#"(() => {
            const reads=[],target={reads};
            for(const name of ['onEvent','onMessageBatch','onHistorySyncBatch','onReceiptBatch','onReceiptBatchBorrowed','onServerAckBatch','onServerAckBatchBorrowed','onEventBatch']) {
                Object.defineProperty(target,name,{get(){reads.push(name);return ()=>{};}});
            }
            Object.defineProperty(target,'historySyncConversationTypes',{get(){reads.push('historySyncConversationTypes');return [];}});
            return target;
        })()"#).unwrap();
        let callbacks = JsEventCallbacks::from_js(value.clone()).unwrap();
        assert_eq!(callbacks.receiver, value);
        let reads: Vec<String> =
            serde_wasm_bindgen::from_value(js_sys::Reflect::get(&value, &"reads".into()).unwrap())
                .unwrap();
        assert_eq!(
            reads,
            [
                "onEvent",
                "onMessageBatch",
                "onHistorySyncBatch",
                "onReceiptBatch",
                "onReceiptBatchBorrowed",
                "onServerAckBatch",
                "onServerAckBatchBorrowed",
                "onEventBatch",
                "historySyncConversationTypes"
            ]
        );
        let value = js_sys::eval(
            "({onEvent(){},get onReceiptBatch(){throw new Error('strict optional');}})",
        )
        .unwrap();
        let error = JsEventCallbacks::from_js(value).err().unwrap();
        assert!(
            matches!(error,crate::errors::BridgeError::InvalidArgument{field,reason} if field=="on_event" && reason=="could not read the optional onReceiptBatch method")
        );
        let value = js_sys::eval("({onEvent(){},onReceiptBatch:42})").unwrap();
        let error = JsEventCallbacks::from_js(value).err().unwrap();
        assert!(
            matches!(error,crate::errors::BridgeError::InvalidArgument{field,reason} if field=="on_event.onReceiptBatch" && reason=="must be a function")
        );
        let callback = js_sys::Function::new_no_args("");
        assert!(
            JsEventCallbacks::from_js(callback.into())
                .unwrap()
                .receiver
                .is_null()
        );
    }
}

include!("wasm_client/generated/preparations.rs");

include!("wasm_client/generated/variant_strings.rs");

include!("wasm_client/generated/nodes.rs");

include!("wasm_client/generated/call_adapters.rs");
