//! Typed return values and parameter enums for wasm-bindgen exported methods.
//!
//! Using `#[derive(Tsify, Serialize)]` auto-generates TypeScript types
//! and eliminates manual `js_sys::Object` construction + `skip_typescript`.

use serde::{Deserialize, Serialize};
use tsify::Tsify;
use whatsapp_rust::wacore;

// ---------------------------------------------------------------------------
// Parameter enums — typed string alternatives for &str dispatch
// ---------------------------------------------------------------------------

/// Media type for upload/download operations.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
pub enum MediaType {
    #[serde(rename = "image")]
    Image,
    #[serde(rename = "video")]
    Video,
    #[serde(rename = "audio")]
    Audio,
    #[serde(rename = "document")]
    Document,
    #[serde(rename = "sticker")]
    Sticker,
    #[serde(rename = "thumbnail-link")]
    ThumbnailLink,
    #[serde(rename = "md-msg-hist")]
    History,
    #[serde(rename = "md-app-state")]
    AppState,
    /// Product catalog image — uses same crypto as Image.
    #[serde(rename = "product-catalog-image")]
    ProductCatalogImage,
    #[serde(rename = "sticker-pack")]
    StickerPack,
    /// Sticker pack preview thumbnail, encrypted with the pack media key.
    #[serde(rename = "thumbnail-sticker-pack")]
    StickerPackThumbnail,
}

impl From<MediaType> for wacore::download::MediaType {
    fn from(mt: MediaType) -> Self {
        match mt {
            MediaType::Image => Self::Image,
            MediaType::Video => Self::Video,
            MediaType::Audio => Self::Audio,
            MediaType::Document => Self::Document,
            MediaType::Sticker => Self::Sticker,
            MediaType::ThumbnailLink => Self::LinkThumbnail,
            MediaType::History => Self::History,
            MediaType::AppState => Self::AppState,
            MediaType::ProductCatalogImage => Self::ProductCatalogImage,
            MediaType::StickerPack => Self::StickerPack,
            MediaType::StickerPackThumbnail => Self::StickerPackThumbnail,
        }
    }
}

/// Block/unblock action.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum BlockAction {
    Block,
    Unblock,
}

/// Presence status.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    Available,
    Unavailable,
}

/// Chat state (typing indicator).
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    Composing,
    Recording,
    Paused,
}

/// Group participant action.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum GroupParticipantAction {
    Add,
    Remove,
    Promote,
    Demote,
    Modify,
}

/// Group setting type.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum GroupSetting {
    Locked,
    Announce,
    MembershipApproval,
}

/// Group member add mode.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum MemberAddMode {
    AdminAdd,
    AllMemberAdd,
}

/// Picture type for profile picture URL.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum PictureType {
    Preview,
    Image,
}

/// Group join request action.
#[derive(Debug, Clone, Copy, Deserialize, Tsify)]
#[serde(rename_all = "snake_case")]
pub enum GroupRequestAction {
    Approve,
    Reject,
}

/// Neutral controls for retransmitting an existing message to one device.
///
/// The encoded message remains a separate byte slice so this small control
/// object never base64-encodes or copies the protobuf payload.
#[derive(Debug, Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct MessageRetransmissionInput {
    pub requester_jid: String,
    pub message_id: String,
    pub retry_count: u32,
    #[tsify(optional)]
    pub recipient_jid: Option<String>,
    pub refresh_group_metadata: bool,
}

// ---------------------------------------------------------------------------
// Result types — serialized return values
// ---------------------------------------------------------------------------

/// What the client's connection state means for work handed to it now.
///
/// The core's `Reachability`, carried across unflattened. A refused call says
/// what happened to that attempt; this says what the client is, which is the
/// only thing that answers whether asking again is worth it — so it is read
/// when the question comes up rather than stamped onto an error that is a fact
/// about one instant.
///
/// `unknown` is not one of the core's: the enum is `#[non_exhaustive]`, and a
/// state added upstream has no name here yet. Naming the gap beats reporting it
/// as one of its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Tsify)]
#[serde(rename_all = "kebab-case")]
pub enum Reachability {
    /// A request sent now has a socket, an authenticated session and a reader
    /// to decode the answer.
    Reachable,
    /// Between connections, with something driving the client back to one.
    /// Nothing is re-sent by that: recovery restores the ability to ask, not
    /// the request that was refused.
    Reconnecting,
    /// A pause is in effect. Not finished, but what ends it is a resume, and
    /// only the application knows when that comes.
    Paused,
    /// Nothing is reading this client, so no answer would be decoded and no
    /// reconnect will be attempted.
    Unsupervised,
    /// The session is over for good: shut down, logged out, replaced, or
    /// refused in a way no reconnect recovers.
    Finished,
    /// A state this version of the bridge has no name for.
    Unknown,
}

impl From<whatsapp_rust::Reachability> for Reachability {
    fn from(state: whatsapp_rust::Reachability) -> Self {
        use whatsapp_rust::Reachability as R;
        match state {
            R::Reachable => Self::Reachable,
            R::Reconnecting => Self::Reconnecting,
            R::Paused => Self::Paused,
            R::Unsupervised => Self::Unsupervised,
            R::Finished => Self::Finished,
            _ => Self::Unknown,
        }
    }
}

/// Result from `encryptMediaStream`.
#[derive(Serialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct EncryptMediaResult {
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub media_key: Vec<u8>,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub file_sha256: Vec<u8>,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub file_enc_sha256: Vec<u8>,
    pub file_length: f64,
}

/// Public portion of one pre-key in a supplied pairwise session bundle.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct SignalPreKeyInput {
    pub key_id: u32,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub public_key: Vec<u8>,
}

/// Signed pre-key in a supplied pairwise session bundle.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct SignalSignedPreKeyInput {
    pub key_id: u32,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub public_key: Vec<u8>,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

/// Inputs required to establish one outgoing pairwise session.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct SignalSessionBundleInput {
    pub registration_id: u32,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub identity_key: Vec<u8>,
    pub signed_pre_key: SignalSignedPreKeyInput,
    #[tsify(optional)]
    pub pre_key: Option<SignalPreKeyInput>,
}

/// One linked-identifier to phone-number mapping supplied by the host.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct LidPnMappingInput {
    pub lid: String,
    pub pn: String,
}

/// A message key for `readMessages`.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct ReadMessageKey {
    pub remote_jid: String,
    pub id: String,
    #[tsify(optional)]
    pub participant: Option<String>,
}

/// Key of an existing message targeted by `sendReaction` / `sendCommentBytes`.
/// The chat JID comes from the method's `jid` argument; `participant` is the
/// original sender (required for group/status targets).
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct TargetMessageKey {
    pub id: String,
    #[tsify(optional)]
    #[serde(default)]
    pub from_me: bool,
    #[tsify(optional)]
    pub participant: Option<String>,
}

/// Options for `getCatalog`. Omitted fields take the core's own defaults; no
/// second default is applied here.
#[derive(Default, Deserialize, Tsify)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogOptionsInput {
    /// WhatsApp catalog application token required for visitor reads.
    pub catalog_visitor_token: Option<String>,
    pub limit: Option<u32>,
    /// Cursor from a previous page's `afterCursor`.
    pub after: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub allow_shop_source: Option<bool>,
}

/// Options for `getCollections`.
///
/// No `before`: the collections query has no backward cursor, so one accepted
/// here would go nowhere.
#[derive(Default, Deserialize, Tsify)]
#[serde(rename_all = "camelCase", default)]
pub struct CollectionOptionsInput {
    /// WhatsApp catalog application token required for visitor reads.
    pub catalog_visitor_token: Option<String>,
    pub collection_limit: Option<u32>,
    /// Products returned inline per collection.
    pub item_limit: Option<u32>,
    pub after: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
}

/// One opening range for a day of the week.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct BusinessHoursConfigInput {
    /// `mon`, `tue`, … as the wire spells them.
    pub day_of_week: String,
    /// `open_24h`, `specific_hours` or `appointment_only`.
    pub mode: String,
    /// Minutes past local midnight. Required by `specific_hours` and rejected
    /// for the other modes, by the core.
    pub open_time: Option<u32>,
    pub close_time: Option<u32>,
}

/// Opening hours for `updateBusinessProfile`.
#[derive(Default, Deserialize, Tsify)]
#[serde(rename_all = "camelCase", default)]
pub struct BusinessHoursUpdateInput {
    /// IANA zone name, e.g. `America/Araguaina`.
    pub timezone: Option<String>,
    pub note: Option<String>,
    pub config: Vec<BusinessHoursConfigInput>,
}

/// A delta on the account's own business profile.
///
/// Absent means "leave alone"; an empty value means "clear" (`""` for text,
/// `[]` for `websites`). The core rejects a delta with nothing set.
#[derive(Default, Deserialize, Tsify)]
#[serde(rename_all = "camelCase", default)]
pub struct BusinessProfileUpdateInput {
    pub address: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub description: Option<String>,
    pub email: Option<String>,
    /// At most two URLs. `[]` clears the list.
    pub websites: Option<Vec<String>>,
    /// Category *ids* from the directory, not names.
    pub categories: Option<Vec<String>>,
    pub business_hours: Option<BusinessHoursUpdateInput>,
}

/// The receipt a `biz-cover-photo` upload returns.
#[derive(Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct CoverPhotoUploadInput {
    /// `fbid` from the upload response.
    pub id: String,
    /// `meta_hmac` from the upload response.
    pub token: String,
    /// `ts` from the upload response, as a string: it is an i64.
    pub timestamp: String,
}

/// Source values the scheduled-send projections read. The core has no single
/// type carrying prepare-plus-publish output, so the operations assemble
/// these from the prepared schedule and its publication result.
pub(crate) struct ScheduledPreparationData {
    pub message_id: String,
    pub reveal_key_id: String,
    pub reveal_key: Vec<u8>,
    pub scheduled_at: f64,
    pub envelope: Vec<u8>,
}

pub(crate) struct ScheduledPublicationData {
    pub message_id: String,
    pub acknowledgement: String,
}

pub(crate) struct ScheduledUnscheduleData {
    pub message_id: String,
    pub acknowledgement: String,
}

include!("wasm_client/generated/projections.rs");

#[cfg(all(test, feature = "client-business"))]
mod generated_projection_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn generated_money_and_nested_absence_preserve_values() {
        let price = whatsapp_rust::features::Price {
            amount_1000: i64::MAX,
            currency: None,
        };
        let serialized = serde_json::to_value(project_price(&price)).unwrap();
        assert_eq!(
            serialized,
            serde_json::json!({"amount1000": "9223372036854775807"})
        );
        let mut hours = whatsapp_rust::wacore::iq::business::BusinessHours::default();
        assert_eq!(
            serde_json::to_value(project_business_hours(&hours)).unwrap(),
            serde_json::json!({})
        );
        hours.business_config = Some(vec![]);
        assert_eq!(
            serde_json::to_value(project_business_hours(&hours)).unwrap(),
            serde_json::json!({"businessConfig": []})
        );
    }

    #[cfg(feature = "client-signal")]
    #[test]
    fn generated_binary_dto_serializes_as_uint8array() {
        let dto = SignalSessionInfoResult {
            base_key: vec![0, 128, 255],
            registration_id: u32::MAX,
        };
        let value = serde_wasm_bindgen::to_value(&dto).unwrap();
        let bytes = js_sys::Reflect::get(&value, &"baseKey".into()).unwrap();
        use wasm_bindgen::JsCast as _;
        assert!(bytes.is_instance_of::<js_sys::Uint8Array>());
        assert_eq!(js_sys::Uint8Array::new(&bytes).to_vec(), [0, 128, 255]);
    }
}

include!("wasm_client/generated/variant_projections.rs");

include!("wasm_client/generated/diagnostics.rs");

/// Result from `getBusinessAgentsIfComplete`. The incomplete variant
/// carries no agents, so an unfinished snapshot can never be read as an
/// empty directory through this type.
#[derive(Serialize, Tsify)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum BusinessAgentsIfCompleteResult {
    #[serde(rename = "complete")]
    Complete { agents: Vec<BusinessAgentResult> },
    #[serde(rename = "incomplete")]
    Incomplete,
}

/// Result from `getAssignedAgentIfComplete`. Complete with no agent
/// means the chat is unassigned or its agent record has not synced.
#[derive(Serialize, Tsify)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AssignedAgentIfCompleteResult {
    #[serde(rename = "complete")]
    Complete { agent: Option<BusinessAgentResult> },
    #[serde(rename = "incomplete")]
    Incomplete,
}

/// Result from `getAssignedChatsIfComplete`. Complete with an empty
/// list means the finished snapshot assigns no chats to the agent.
#[derive(Serialize, Tsify)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AssignedChatsIfCompleteResult {
    #[serde(rename = "complete")]
    Complete { chats: Vec<String> },
    #[serde(rename = "incomplete")]
    Incomplete,
}

/// Wallpaper half of a shared chat theme input. The custom-image variant
/// is deliberately absent: uploaded wallpapers enter through
/// `setChatThemeCustomImage`, never through a preset the caller composed.
#[derive(Debug, Clone, Deserialize, Tsify)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum ChatWallpaperInput {
    #[serde(rename = "default")]
    Default { doodle_enabled: bool },
    #[serde(rename = "solid")]
    Solid {
        background_light_argb: u32,
        background_dark_argb: u32,
        doodle_enabled: bool,
        doodle_light_argb: Option<u32>,
        doodle_dark_argb: Option<u32>,
    },
    #[serde(rename = "stock")]
    Stock {
        stock_image_id: String,
        dim_level: Option<f64>,
    },
    #[serde(rename = "animated")]
    Animated {
        animated_wallpaper_id: String,
        dim_level: Option<f64>,
    },
}

/// Shared chat theme input for `setChatTheme`. Either half may be absent;
/// an entirely empty theme is refused by the core validation.
#[derive(Debug, Clone, Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct ChatThemeInput {
    pub color_scheme_id: Option<String>,
    pub wallpaper: Option<ChatWallpaperInput>,
}

impl From<ChatWallpaperInput> for whatsapp_rust::features::ChatWallpaper {
    fn from(input: ChatWallpaperInput) -> Self {
        match input {
            ChatWallpaperInput::Default { doodle_enabled } => {
                whatsapp_rust::features::ChatWallpaper::Default { doodle_enabled }
            }
            ChatWallpaperInput::Solid {
                background_light_argb,
                background_dark_argb,
                doodle_enabled,
                doodle_light_argb,
                doodle_dark_argb,
            } => whatsapp_rust::features::ChatWallpaper::Solid {
                background_light_argb,
                background_dark_argb,
                doodle_enabled,
                doodle_light_argb,
                doodle_dark_argb,
            },
            ChatWallpaperInput::Stock {
                stock_image_id,
                dim_level,
            } => whatsapp_rust::features::ChatWallpaper::Stock {
                stock_image_id,
                dim_level: dim_level.map(|level| level as f32),
            },
            ChatWallpaperInput::Animated {
                animated_wallpaper_id,
                dim_level,
            } => whatsapp_rust::features::ChatWallpaper::Animated {
                animated_wallpaper_id,
                dim_level: dim_level.map(|level| level as f32),
            },
        }
    }
}

impl From<ChatThemeInput> for whatsapp_rust::features::ChatTheme {
    fn from(input: ChatThemeInput) -> Self {
        whatsapp_rust::features::ChatTheme::new(
            input.color_scheme_id,
            input.wallpaper.map(Into::into),
        )
    }
}

/// Which theme operation produced a [`ChatThemeError`], so validation
/// failures name the argument the caller actually passed for that
/// operation. The standalone custom-image operation names its own
/// `image`, `colorSchemeId`, and `dimLevel` arguments; nested values
/// inside `setChatTheme`'s `theme` argument stay attributed to `theme`.
#[cfg(feature = "client-chat-theme")]
pub(crate) enum ChatThemeOp {
    Set,
    Clear,
    CustomImage,
}

/// Map a core chat-theme failure onto the bridge error surface.
/// Validation failures keep their typed cause and the real field for
/// the operation; send and upload failures delegate to the existing
/// `BridgeError` conversions (not-connected, no-recipient-device, the
/// upload error-chain classification) instead of collapsing to
/// `internal`. Runtime failures are never reclassified as arguments.
#[cfg(feature = "client-chat-theme")]
pub(crate) fn chat_theme_bridge_error(
    error: whatsapp_rust::features::ChatThemeError,
    op: ChatThemeOp,
) -> crate::errors::BridgeError {
    use whatsapp_rust::features::ChatThemeError;
    use whatsapp_rust::wacore::types::chat_theme::ChatThemeValidationError;
    match error {
        // `set` and `clear` can only produce InvalidRequest from chat
        // validation. The custom-image operation pre-validates its
        // image argument in the bridge before calling the SDK, so its
        // remaining InvalidRequest is the chat validation too.
        ChatThemeError::InvalidRequest(message) => crate::errors::invalid_arg("jid", message),
        ChatThemeError::Validation(validation) => {
            let field = match validation {
                ChatThemeValidationError::EmptyTheme => "theme",
                ChatThemeValidationError::EmptyColorSchemeId => {
                    if matches!(op, ChatThemeOp::CustomImage) {
                        "colorSchemeId"
                    } else {
                        "theme"
                    }
                }
                ChatThemeValidationError::InvalidDimLevel(_) => {
                    if matches!(op, ChatThemeOp::CustomImage) {
                        "dimLevel"
                    } else {
                        "theme"
                    }
                }
                ChatThemeValidationError::EmptyStockImageId
                | ChatThemeValidationError::EmptyAnimatedWallpaperId => "theme",
                ChatThemeValidationError::EmptyDirectPath
                | ChatThemeValidationError::InvalidCustomImageFieldLength { .. } => {
                    if matches!(op, ChatThemeOp::CustomImage) {
                        "image"
                    } else {
                        "theme"
                    }
                }
                // Future validation variants are core/bridge version
                // skew, not a caller argument this build can name.
                other => {
                    return crate::errors::internal(format!(
                        "unknown chat theme validation error: {other:?}"
                    ));
                }
            };
            crate::errors::invalid_arg(field, validation.to_string())
        }
        ChatThemeError::Send(send) => crate::errors::BridgeError::from(send),
        ChatThemeError::Upload(upload) => crate::errors::BridgeError::from(upload),
        // Future core variants are version skew: surface them as a
        // diagnosable internal failure instead of inventing an
        // argument name or panicking on a non-exhaustive match.
        other => crate::errors::internal(format!("unknown chat theme error: {other:?}")),
    }
}

#[cfg(all(test, feature = "client-business"))]
mod gated_directory_result_tests {
    use super::*;
    // Alias `#[test]` -> wasm_bindgen_test so these run on wasm32 via
    // `wasm-pack test --node` (the crate has no native test target).
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn synthetic_agent() -> whatsapp_rust::wacore::types::events::BusinessAgent {
        whatsapp_rust::wacore::types::events::BusinessAgent::builder()
            .id("agent-1".to_owned())
            .name("Desk".to_owned())
            .maybe_device_id(Some(0))
            .deleted(false)
            .is_me(true)
            .build()
    }

    // Coverage note: these tests pin the exported conversion and wire
    // shapes only. They construct result values directly, so readiness
    // itself is not exercised here; the SDK's own tests prove when a
    // snapshot may read as complete.
    #[test]
    fn project_business_agent_maps_every_field() {
        let projected = project_business_agent(&synthetic_agent());
        assert_eq!(projected.id, "agent-1");
        assert_eq!(projected.name, "Desk");
        assert_eq!(projected.device_id, Some(0));
        assert!(!projected.deleted);
        assert!(projected.is_me);
    }

    #[test]
    fn gated_results_cross_the_boundary_with_the_production_conversion() {
        // Exercise the same `to_ts`/`Tsify` conversion the exported
        // operations use, then assert on the resulting `JsValue` shapes
        // a JS consumer actually receives.
        fn to_js<T>(value: T) -> wasm_bindgen::JsValue
        where
            T: Tsify + serde::Serialize,
        {
            crate::wasm_client::to_ts(value).unwrap().into()
        }
        fn field(value: &wasm_bindgen::JsValue, name: &str) -> wasm_bindgen::JsValue {
            js_sys::Reflect::get(value, &name.into()).unwrap()
        }
        fn state_of(value: &wasm_bindgen::JsValue) -> String {
            field(value, "state")
                .as_string()
                .expect("state is a string")
        }
        fn has(value: &wasm_bindgen::JsValue, name: &str) -> bool {
            js_sys::Reflect::has(value, &name.into()).unwrap()
        }

        let agent = project_business_agent(&synthetic_agent());
        let second_agent = project_business_agent(&synthetic_agent());

        let agents = to_js(BusinessAgentsIfCompleteResult::Complete {
            agents: vec![agent],
        });
        assert_eq!(state_of(&agents), "complete");
        let agents_array = js_sys::Array::from(&field(&agents, "agents"));
        assert_eq!(agents_array.length(), 1);
        let first = agents_array.get(0);
        assert_eq!(field(&first, "id").as_string().unwrap(), "agent-1");
        assert_eq!(field(&first, "deviceId").as_f64(), Some(0.0));
        assert_eq!(field(&first, "isMe").as_bool(), Some(true));

        let empty_agents = to_js(BusinessAgentsIfCompleteResult::Complete { agents: vec![] });
        assert_eq!(state_of(&empty_agents), "complete");
        assert_eq!(
            js_sys::Array::from(&field(&empty_agents, "agents")).length(),
            0
        );

        let incomplete_agents = to_js(BusinessAgentsIfCompleteResult::Incomplete);
        assert_eq!(state_of(&incomplete_agents), "incomplete");
        assert!(!has(&incomplete_agents, "agents"));

        let assigned = to_js(AssignedAgentIfCompleteResult::Complete {
            agent: Some(second_agent),
        });
        assert_eq!(state_of(&assigned), "complete");
        assert_eq!(
            field(&field(&assigned, "agent"), "id").as_string().unwrap(),
            "agent-1"
        );

        let unassigned = to_js(AssignedAgentIfCompleteResult::Complete { agent: None });
        assert_eq!(state_of(&unassigned), "complete");
        assert!(has(&unassigned, "agent"));
        assert!(field(&unassigned, "agent").is_undefined());

        let incomplete_agent = to_js(AssignedAgentIfCompleteResult::Incomplete);
        assert_eq!(state_of(&incomplete_agent), "incomplete");
        assert!(!has(&incomplete_agent, "agent"));

        let chats = to_js(AssignedChatsIfCompleteResult::Complete {
            chats: vec!["15550000001@s.whatsapp.net".to_owned()],
        });
        assert_eq!(state_of(&chats), "complete");
        let chats_array = js_sys::Array::from(&field(&chats, "chats"));
        assert_eq!(chats_array.length(), 1);
        assert_eq!(
            chats_array.get(0).as_string().unwrap(),
            "15550000001@s.whatsapp.net"
        );

        let empty_chats = to_js(AssignedChatsIfCompleteResult::Complete { chats: vec![] });
        assert_eq!(state_of(&empty_chats), "complete");
        assert_eq!(
            js_sys::Array::from(&field(&empty_chats, "chats")).length(),
            0
        );

        let incomplete_chats = to_js(AssignedChatsIfCompleteResult::Incomplete);
        assert_eq!(state_of(&incomplete_chats), "incomplete");
        assert!(!has(&incomplete_chats, "chats"));
    }
}

#[cfg(all(test, feature = "client-chat-theme"))]
mod chat_theme_error_tests {
    use super::*;
    // Alias `#[test]` -> wasm_bindgen_test so these run on wasm32 via
    // `wasm-pack test --node` (the crate has no native test target).
    use wasm_bindgen_test::wasm_bindgen_test as test;

    use whatsapp_rust::features::ChatThemeError;
    use whatsapp_rust::wacore::types::chat_theme::ChatThemeValidationError;

    fn field_of(error: &crate::errors::BridgeError) -> Option<&str> {
        match error {
            crate::errors::BridgeError::InvalidArgument { field, .. } => Some(field.as_str()),
            _ => None,
        }
    }

    #[test]
    fn send_failures_keep_the_existing_send_conversion() {
        for op in [
            ChatThemeOp::Set,
            ChatThemeOp::Clear,
            ChatThemeOp::CustomImage,
        ] {
            let error = chat_theme_bridge_error(
                ChatThemeError::Send(whatsapp_rust::SendError::NotLoggedIn),
                op,
            );
            assert!(
                matches!(error, crate::errors::BridgeError::NotConnected),
                "not-logged-in must stay not-connected, got {error:?}"
            );
        }
        let error = chat_theme_bridge_error(
            ChatThemeError::Send(whatsapp_rust::SendError::InvalidRequest("inner".into())),
            ChatThemeOp::Set,
        );
        assert_eq!(field_of(&error), Some("request"));
        let upload = || {
            whatsapp_rust::ClientUploadError::SourceIo(std::io::Error::new(
                std::io::ErrorKind::Other,
                "uplink",
            ))
        };
        let mapped =
            chat_theme_bridge_error(ChatThemeError::Upload(upload()), ChatThemeOp::CustomImage);
        assert_eq!(
            format!("{mapped:?}"),
            format!("{:?}", crate::errors::BridgeError::from(upload()))
        );
    }

    #[test]
    fn validation_failures_name_the_real_field_per_operation() {
        let cases: &[(ChatThemeValidationError, ChatThemeOp, &str)] = &[
            (
                ChatThemeValidationError::EmptyTheme,
                ChatThemeOp::Set,
                "theme",
            ),
            (
                ChatThemeValidationError::EmptyColorSchemeId,
                ChatThemeOp::Set,
                "theme",
            ),
            (
                ChatThemeValidationError::EmptyColorSchemeId,
                ChatThemeOp::CustomImage,
                "colorSchemeId",
            ),
            (
                ChatThemeValidationError::InvalidDimLevel(2.0),
                ChatThemeOp::Set,
                "theme",
            ),
            (
                ChatThemeValidationError::InvalidDimLevel(2.0),
                ChatThemeOp::CustomImage,
                "dimLevel",
            ),
            (
                ChatThemeValidationError::EmptyStockImageId,
                ChatThemeOp::Set,
                "theme",
            ),
            (
                ChatThemeValidationError::EmptyDirectPath,
                ChatThemeOp::CustomImage,
                "image",
            ),
        ];
        for (validation, op, field) in cases {
            let error = chat_theme_bridge_error(
                ChatThemeError::Validation(validation.clone()),
                match op {
                    ChatThemeOp::Set => ChatThemeOp::Set,
                    ChatThemeOp::Clear => ChatThemeOp::Clear,
                    ChatThemeOp::CustomImage => ChatThemeOp::CustomImage,
                },
            );
            assert_eq!(field_of(&error), Some(*field), "{validation:?}");
        }
    }

    #[test]
    fn invalid_requests_name_the_jid_argument() {
        for op in [
            ChatThemeOp::Set,
            ChatThemeOp::Clear,
            ChatThemeOp::CustomImage,
        ] {
            let error = chat_theme_bridge_error(
                ChatThemeError::InvalidRequest(
                    "shared chat themes require a DM or group JID".into(),
                ),
                op,
            );
            assert_eq!(field_of(&error), Some("jid"));
        }
    }
}
