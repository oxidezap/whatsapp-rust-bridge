use super::*;

pub(super) fn catalog() -> Vec<Operation> {
    vec![
        Operation {
            attributes: attributes(quote!(
                /// Send an E2E encrypted message from protobuf bytes.
                /// Use `encodeProto('Message', obj)` on the JS side to produce the bytes.
                #[wasm_bindgen(js_name = sendMessageBytes)]
            )),
            signature: parse_quote!(
                async fn send_message_bytes(
                    &self,
                    jid: &str,
                    bytes: &[u8],
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Message {
                binding: parse_quote!((to, msg)),
                jid: parse_quote!(jid),
                bytes: parse_quote!(bytes),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.send_message(to, msg)),
            output: ReturnAdapter::Codec(OutputCodec::Value {
                codec: ValueCodec::MessageId,
                error: None,
            }),
        },
        Operation {
            attributes: attributes(quote!(
                /// Low-level message relay from protobuf binary bytes.
                #[wasm_bindgen(js_name = relayMessageBytes)]
            )),
            signature: parse_quote!(
                async fn relay_message_bytes(
                    &self,
                    jid: &str,
                    bytes: &[u8],
                    message_id: Option<String>,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Message {
                    binding: parse_quote!((to, msg)),
                    jid: parse_quote!(jid),
                    bytes: parse_quote!(bytes),
                },
                Input::Codec(InputCodec::SendOptions {
                    binding: parse_quote!(options),
                    status: false,
                    extra_nodes: None,
                    group_freshness: None,
                    device_freshness: None,
                    message_id: parse_quote!(message_id),
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(send_message_with_options(client, to, msg, options)),
            output: ReturnAdapter::Direct,
        },
        Operation {
            attributes: attributes(quote!(
                /// Send an E2E message with neutral core-owned controls.
                ///
                /// Child nodes are converted only at the boundary. Routing, cache policy,
                /// encryption and reserved-node validation remain owned by the core.
                #[wasm_bindgen(js_name = relayMessageBytesWithOptions)]
            )),
            signature: parse_quote!(
                async fn relay_message_bytes_with_options(
                    &self,
                    jid: &str,
                    bytes: &[u8],
                    message_id: Option<String>,
                    extra_nodes: JsBinaryNodeArray,
                    refresh_group_metadata: bool,
                    refresh_devices: bool,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Message {
                    binding: parse_quote!((to, msg)),
                    jid: parse_quote!(jid),
                    bytes: parse_quote!(bytes),
                },
                Input::Codec(InputCodec::SendOptions {
                    binding: parse_quote!(options),
                    status: false,
                    extra_nodes: Some(parse_quote!(extra_nodes)),
                    group_freshness: Some(parse_quote!(refresh_group_metadata)),
                    device_freshness: Some(parse_quote!(refresh_devices)),
                    message_id: parse_quote!(message_id),
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(send_message_with_options(client, to, msg, options)),
            output: ReturnAdapter::Direct,
        },
        Operation {
            attributes: attributes(quote!(
                /// Retransmit an existing message to one requesting device.
                #[wasm_bindgen(js_name = retransmitMessageBytes)]
            )),
            signature: parse_quote!(
                async fn retransmit_message_bytes(
                    &self,
                    chat_jid: &str,
                    bytes: &[u8],
                    #[wasm_bindgen(unchecked_param_type = "MessageRetransmissionInput")] input: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Decode {
                    binding: parse_quote!(input),
                    ty: parse_quote!(crate::result_types::MessageRetransmissionInput),
                    field: parse_quote!("input"),
                    value: parse_quote!(input),
                },
                Input::Message {
                    binding: parse_quote!((chat, msg)),
                    jid: parse_quote!(chat_jid),
                    bytes: parse_quote!(bytes),
                },
                Input::Jid {
                    binding: parse_quote!(requester),
                    value: parse_quote!(&input.requester_jid),
                },
                Input::Preparation(Preparation::Retransmission),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Unwaited(Unwaited::ConnectionBound),
            call: parse_quote!(client.retransmit_message(request)),
            output: ReturnAdapter::Unit,
        },
        Operation {
            attributes: attributes(quote!(
                /// Edit a previously sent message from protobuf bytes.
                ///
                /// `stanzaId` overrides the edit's outer stanza id; omitted, the engine
                /// mints a fresh one. Pinning an existing message's id is best-effort —
                /// the server may dedupe against the outer id — so the visible outcome is
                /// not guaranteed. Returns the edited message's id, as before.
                #[wasm_bindgen(js_name = editMessageBytes)]
            )),
            signature: parse_quote!(
                async fn edit_message_bytes(
                    &self,
                    jid: &str,
                    message_id: &str,
                    bytes: &[u8],
                    stanza_id: Option<String>,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Message {
                    binding: parse_quote!((to, msg)),
                    jid: parse_quote!(jid),
                    bytes: parse_quote!(bytes),
                },
                Input::Preparation(Preparation::EditOptions),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.edit_message_raw(to, message_id, msg, options)),
            output: ReturnAdapter::Codec(OutputCodec::Value {
                codec: ValueCodec::MessageId,
                error: None,
            }),
        },
        Operation {
            attributes: attributes(quote!(
                /// Revoke (delete) a sent message.
                #[wasm_bindgen(js_name = revokeMessage)]
            )),
            signature: parse_quote!(
                async fn revoke_message(
                    &self,
                    jid: &str,
                    message_id: &str,
                    participant: Option<String>,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Jid {
                    binding: parse_quote!(to),
                    value: parse_quote!(jid),
                },
                Input::Preparation(Preparation::Revoke),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.revoke_message_raw(to, message_id, revoke_type)),
            output: ReturnAdapter::Unit,
        },
        Operation {
            attributes: attributes(quote!(
                /// Request on-demand message history from the primary phone.
                /// Returns the message ID of the PDO request.
                /// Results will arrive as history_sync events.
                #[wasm_bindgen(js_name = fetchMessageHistory)]
            )),
            signature: parse_quote!(
                async fn fetch_message_history(
                    &self,
                    count: i32,
                    chat_jid: &str,
                    oldest_msg_id: &str,
                    oldest_msg_from_me: bool,
                    oldest_msg_timestamp_ms: f64,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(chat),
                value: parse_quote!(chat_jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.fetch_message_history(
                &chat,
                oldest_msg_id,
                oldest_msg_from_me,
                oldest_msg_timestamp_ms as i64,
                count,
            )),
            output: ReturnAdapter::Codec(OutputCodec::Value {
                codec: ValueCodec::Identity,
                error: None,
            }),
        },
        Operation {
            attributes: attributes(quote!(
                /// Send a chat state update (typing indicator).
                #[wasm_bindgen(js_name = sendChatState)]
            )),
            signature: parse_quote!(
                async fn send_chat_state(
                    &self,
                    jid: &str,
                    #[wasm_bindgen(unchecked_param_type = "ChatState")] state: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Decode {
                    binding: parse_quote!(state),
                    ty: parse_quote!(crate::result_types::ChatState),
                    field: parse_quote!("state"),
                    value: parse_quote!(state),
                },
                Input::Jid {
                    binding: parse_quote!(to),
                    value: parse_quote!(jid),
                },
                Input::Codec(InputCodec::Enum {
                    binding: parse_quote!(chat_state),
                    value: parse_quote!(state),
                    source: parse_quote!(crate::result_types::ChatState),
                    target: parse_quote!(whatsapp_rust::wacore::types::presence::ChatActivity),
                    variants: vec![
                        (parse_quote!(Composing), parse_quote!(Typing)),
                        (parse_quote!(Recording), parse_quote!(RecordingAudio)),
                        (parse_quote!(Paused), parse_quote!(Idle)),
                    ],
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Unwaited(Unwaited::ConnectionBound),
            call: parse_quote!(client.chatstate().send(&to, chat_state)),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Create and send a poll. Returns `{ messageId, messageSecret }`.
                ///
                /// The `messageSecret` (32 bytes) is needed to decrypt votes later.
                #[wasm_bindgen(js_name = createPoll)]
            )),
            signature: parse_quote!(
                async fn create_poll(
                    &self,
                    jid: &str,
                    name: &str,
                    options: Vec<String>,
                    selectable_count: u32,
                ) -> Result<Ts<crate::result_types::CreatePollResult>, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(to),
                value: parse_quote!(jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.polls().create(&to, name, &options, selectable_count)),
            output: ReturnAdapter::Dto {
                projection: Projection::CreatePoll,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Vote on a poll. Returns message ID.
                #[wasm_bindgen(js_name = votePoll)]
            )),
            signature: parse_quote!(
                async fn vote_poll(
                    &self,
                    chat_jid: &str,
                    poll_msg_id: &str,
                    poll_creator_jid: &str,
                    message_secret: &[u8],
                    option_names: Vec<String>,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Jid {
                    binding: parse_quote!(chat),
                    value: parse_quote!(chat_jid),
                },
                Input::Jid {
                    binding: parse_quote!(creator),
                    value: parse_quote!(poll_creator_jid),
                },
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.polls().vote_raw(
                &chat,
                poll_msg_id,
                &creator,
                message_secret,
                &option_names
            )),
            output: ReturnAdapter::Codec(OutputCodec::Value {
                codec: ValueCodec::MessageId,
                error: None,
            }),
        },
        Operation {
            attributes: attributes(quote!(
                /// Send a status/story message to specified recipients.
                /// Use `encodeProto('Message', obj)` on the JS side to produce the bytes.
                #[wasm_bindgen(js_name = sendStatusMessageBytes)]
            )),
            signature: parse_quote!(
                async fn send_status_message_bytes(
                    &self,
                    bytes: &[u8],
                    recipients: Vec<String>,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Preparation(Preparation::StatusMessage)],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(send_status_message_with_options(
                client,
                msg,
                recipients,
                whatsapp_rust::StatusSendOptions::default(),
            )),
            output: ReturnAdapter::Direct,
        },
        Operation {
            attributes: attributes(quote!(
                /// Send a status message with a caller-provided ID, neutral child nodes and
                /// an explicit recipient-device freshness policy.
                #[wasm_bindgen(js_name = sendStatusMessageBytesWithOptions)]
            )),
            signature: parse_quote!(
                async fn send_status_message_bytes_with_options(
                    &self,
                    bytes: &[u8],
                    recipients: Vec<String>,
                    message_id: Option<String>,
                    extra_nodes: JsBinaryNodeArray,
                    refresh_devices: bool,
                ) -> Result<String, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Codec(InputCodec::SendOptions {
                    binding: parse_quote!(options),
                    status: true,
                    extra_nodes: Some(parse_quote!(extra_nodes)),
                    group_freshness: None,
                    device_freshness: Some(parse_quote!(refresh_devices)),
                    message_id: parse_quote!(message_id),
                }),
                Input::Preparation(Preparation::StatusMessage),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(send_status_message_with_options(
                client, msg, recipients, options
            )),
            output: ReturnAdapter::Direct,
        },
        Operation {
            attributes: attributes(quote!(
                /// Mark messages as read by sending read receipts.
                ///
                /// Held per chat rather than once for the batch: the core stamps the
                /// receipt's timestamp inside `mark_as_read`, so each one is sampled after
                /// its own wait rather than at the call the host made. Only the first of
                /// them can be withdrawn — after that the call has already sent something.
                #[wasm_bindgen(js_name = readMessages)]
            )),
            signature: parse_quote!(
                async fn read_messages(
                    &self,
                    #[wasm_bindgen(unchecked_param_type = "ReadMessageKey[]")] keys: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::CommittedReceipts,
            call: parse_quote!(client.mark_as_read(&chat, participant.as_ref(), &id_refs)),
            output: ReturnAdapter::Unit,
        },
        Operation {
            attributes: attributes(quote!(
                /// Mark voice/video notes as played by sending played receipts
                /// (`<receipt type="played"|"played-self">`). Groups keys by chat +
                /// participant exactly like [`Self::read_messages`]; the core picks
                /// `played` vs `played-self` (newsletters) and sets `participant` only for
                /// group/broadcast chats, so the JS side just hands over the message keys.
                #[wasm_bindgen(js_name = markPlayed)]
            )),
            signature: parse_quote!(
                async fn mark_played(
                    &self,
                    #[wasm_bindgen(unchecked_param_type = "ReadMessageKey[]")] keys: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::CommittedReceipts,
            call: parse_quote!(client.mark_as_played(&chat, participant.as_ref(), &id_refs)),
            output: ReturnAdapter::Unit,
        },
        Operation {
            attributes: attributes(quote!(
                /// Seal a message for the server to post at `sendAt` (unix seconds)
                /// without sending it yet.
                ///
                /// Returns the reserved message id, the reveal key id and key to
                /// retain for cancellation, the scheduled time, and the sealed
                /// envelope bytes. The sealed schedule is retained on this client
                /// under its reveal key ID until `publishScheduledMessage` takes
                /// it. Retain the returned reveal data before publishing: without
                /// it the message cannot be unscheduled if this client goes away.
                #[wasm_bindgen(js_name = prepareScheduledMessage)]
            )),
            signature: parse_quote!(
                async fn prepare_scheduled_message(
                    &self,
                    jid: &str,
                    bytes: &[u8],
                    send_at: f64,
                ) -> Result<
                    Ts<crate::result_types::ScheduledMessagePreparation>,
                    crate::errors::BridgeError,
                >
            ),
            inputs: vec![Input::Message {
                binding: parse_quote!((to, msg)),
                jid: parse_quote!(jid),
                bytes: parse_quote!(bytes),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Immediate,
            admission: Admission::Online,
            call: parse_quote!({
                let send_at = if send_at.is_finite() && send_at >= 0.0 && send_at.fract() == 0.0 {
                    send_at as u64
                } else {
                    return Err(crate::errors::invalid_arg(
                        "sendAt",
                        "scheduled time must be a non-negative integer in unix seconds",
                    ));
                };
                let arc = (*client).clone();
                let prepared = arc.scheduled().prepare(to, msg, send_at)?;
                let reveal_key_id = prepared.reveal_key_id().to_owned();
                let data = crate::result_types::ScheduledPreparationData {
                    message_id: prepared
                        .message_ref()
                        .map_err(|error| {
                            crate::errors::invalid_arg("messageId", error.to_string())
                        })?
                        .id()
                        .clone()
                        .into_string(),
                    reveal_key: prepared.reveal_key().as_bytes().to_vec(),
                    scheduled_at: prepared.scheduled_at() as f64,
                    envelope: waproto::codec::message_to_vec(prepared.envelope()),
                    reveal_key_id: reveal_key_id.clone(),
                };
                operation_client.retain_scheduled_prepared(reveal_key_id, &arc, prepared)?;
                data
            }),
            output: ReturnAdapter::Dto {
                projection: Projection::ScheduledPreparation,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Publish a schedule sealed by `prepareScheduledMessage`, retained
                /// on this client under its reveal key ID.
                ///
                /// The retained schedule is consumed by a successful publish. A
                /// failed publish (a pre-write error, or a rejected server
                /// acknowledgement) leaves it retained for a retry. Returns the
                /// reserved message id and the server acknowledgement.
                #[wasm_bindgen(js_name = publishScheduledMessage)]
            )),
            signature: parse_quote!(
                async fn publish_scheduled_message(
                    &self,
                    reveal_key_id: &str,
                ) -> Result<
                    Ts<crate::result_types::ScheduledMessagePublication>,
                    crate::errors::BridgeError,
                >
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Immediate,
            admission: Admission::Online,
            call: parse_quote!({
                let _ = client;
                crate::wasm_client::messaging::publish_retained_scheduled(
                    &operation_client,
                    reveal_key_id,
                )
                .await?
            }),
            output: ReturnAdapter::Dto {
                projection: Projection::ScheduledPublication,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Drop a schedule sealed by `prepareScheduledMessage` without
                /// publishing it, releasing its retained slot.
                ///
                /// Returns whether a schedule was retained under the reveal key
                /// ID. This is local only: nothing crosses the wire, and a
                /// schedule that already published is not affected.
                #[wasm_bindgen(js_name = discardPreparedScheduledMessage)]
            )),
            signature: parse_quote!(
                async fn discard_prepared_scheduled_message(
                    &self,
                    reveal_key_id: &str,
                ) -> Result<bool, crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Unwaited(Unwaited::Local),
            call: parse_quote!({
                let _ = client;
                crate::wasm_client::messaging::discard_retained_scheduled(
                    &operation_client,
                    reveal_key_id,
                )
            }),
            output: ReturnAdapter::Codec(OutputCodec::Value {
                codec: ValueCodec::Identity,
                error: None,
            }),
        },
        Operation {
            attributes: attributes(quote!(
                /// Cancel a previously scheduled message that has not posted yet.
                ///
                /// `senderJid` is the original author for group schedules sent by this
                /// account; omit it for direct chats. Returns the acknowledgement the
                /// server gave the cancellation.
                #[wasm_bindgen(js_name = unscheduleMessage)]
            )),
            signature: parse_quote!(
                async fn unschedule_message(
                    &self,
                    chat_jid: &str,
                    message_id: &str,
                    reveal_key_id: &str,
                    sender_jid: Option<String>,
                ) -> Result<
                    Ts<crate::result_types::ScheduledUnscheduleResult>,
                    crate::errors::BridgeError,
                >
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(to),
                value: parse_quote!(chat_jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Immediate,
            admission: Admission::Online,
            call: parse_quote!({
                if reveal_key_id.is_empty() {
                    return Err(crate::errors::invalid_arg(
                        "revealKeyId",
                        "reveal key ID must not be empty",
                    ));
                }
                let sender = sender_jid.as_deref().map(parse_jid).transpose()?;
                let target = whatsapp_rust::MessageRef::new(
                    &to,
                    whatsapp_rust::MessageId::new(message_id).map_err(|error| {
                        crate::errors::invalid_arg("messageId", error.to_string())
                    })?,
                    sender.as_ref(),
                    true,
                )
                .map_err(|error| {
                    crate::errors::message_reference_error(
                        &error,
                        "messageId",
                        "chatJid",
                        "senderJid",
                    )
                })?;
                let result = client
                    .scheduled()
                    .unschedule(&target, reveal_key_id)
                    .await?;
                let acknowledgement = match &result.acknowledgement {
                    whatsapp_rust::ScheduledAcknowledgement::Accepted => "accepted",
                    whatsapp_rust::ScheduledAcknowledgement::Rejected { .. } => "rejected",
                    _ => "indeterminate",
                };
                crate::result_types::ScheduledUnscheduleData {
                    message_id: result.send.message_id.into_string(),
                    acknowledgement: acknowledgement.to_string(),
                }
            }),
            output: ReturnAdapter::Dto {
                projection: Projection::ScheduledUnschedule,
                envelope: Envelope::Value,
            },
        },
    ]
}
