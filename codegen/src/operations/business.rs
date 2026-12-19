use super::*;

pub(super) fn catalog() -> Vec<Operation> {
    vec![
        Operation {
            attributes: attributes(quote!(
                /// Get business profile information for a JID.
                #[wasm_bindgen(js_name = getBusinessProfile)]
            )),
            signature: parse_quote!(
                async fn get_business_profile(
                    &self,
                    jid: &str,
                ) -> Result<Option<Ts<crate::result_types::BusinessProfileResult>>, crate::errors::BridgeError>
            ),
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            inputs: vec![Input::Jid {
                binding: parse_quote!(target_jid),
                value: parse_quote!(jid),
            }],
            admission: Admission::Online,
            call: parse_quote!(client.get_business_profile(&target_jid)),
            output: ReturnAdapter::Dto {
                projection: Projection::BusinessProfile,
                envelope: Envelope::Optional,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Look up an order's line items and totals.
                ///
                /// Both `orderId` and `token` come from the order message itself; the token
                /// is a per-order capability, so an order cannot be read without it.
                #[wasm_bindgen(js_name = getOrder)]
            )),
            signature: parse_quote!(
                async fn get_order(
                    &self,
                    jid: &str,
                    order_id: &str,
                    token: &str,
                ) -> Result<Ts<crate::result_types::OrderResult>, crate::errors::BridgeError>
            ),
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            inputs: vec![Input::Jid {
                binding: parse_quote!(target),
                value: parse_quote!(jid),
            }],
            admission: Admission::Online,
            call: parse_quote!(client.business().get_order(&target, order_id, token)),
            output: ReturnAdapter::Dto {
                projection: Projection::Order,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Remove the business profile's cover photo, by the `fbid` it was set with.
                #[wasm_bindgen(js_name = removeBusinessCoverPhoto)]
            )),
            signature: parse_quote!(
                async fn remove_business_cover_photo(
                    &self,
                    id: &str,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            inputs: vec![],
            admission: Admission::Online,
            call: parse_quote!(client.business().remove_cover_photo(id)),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Fetch one page of a business's product catalog.
                ///
                /// Paginate by feeding `afterCursor` back through `options.after` until it
                /// comes back absent.
                #[wasm_bindgen(js_name = getCatalog)]
            )),
            signature: parse_quote!(
                async fn get_catalog(
                    &self,
                    jid: &str,
                    #[wasm_bindgen(unchecked_optional_param_type = "CatalogOptionsInput | null")]
                    options: JsValue,
                ) -> Result<Ts<crate::result_types::CatalogResult>, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Jid {
                    binding: parse_quote!(target),
                    value: parse_quote!(jid),
                },
                Input::Decode {
                    binding: parse_quote!(options),
                    ty: parse_quote!(Option<crate::result_types::CatalogOptionsInput>),
                    field: parse_quote!("options"),
                    value: parse_quote!(options),
                },
                Input::Codec(InputCodec::DefaultOverlay {
                    binding: parse_quote!(opts),
                    input: parse_quote!(options),
                    ty: parse_quote!(whatsapp_rust::features::CatalogOptions),
                    optional: vec![
                        (parse_quote!(limit), parse_quote!(limit)),
                        (parse_quote!(image_width), parse_quote!(image_width)),
                        (parse_quote!(image_height), parse_quote!(image_height)),
                        (
                            parse_quote!(allow_shop_source),
                            parse_quote!(allow_shop_source),
                        ),
                    ],
                    direct: vec![(parse_quote!(after), parse_quote!(after))],
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                let business = client.business();
                let business = match input.catalog_visitor_token.as_deref() {
                    Some(token) => business.with_catalog_visitor_token(token),
                    None => business,
                };
                business.get_catalog(&target, &opts).await
            }),
            output: ReturnAdapter::Dto {
                projection: Projection::Catalog,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Fetch one page of a business's product collections, each with its first
                /// products inline.
                #[wasm_bindgen(js_name = getCollections)]
            )),
            signature: parse_quote!(
                async fn get_collections(
                    &self,
                    jid: &str,
                    #[wasm_bindgen(unchecked_optional_param_type = "CollectionOptionsInput | null")]
                    options: JsValue,
                ) -> Result<Ts<crate::result_types::CollectionsResult>, crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Decode {
                    binding: parse_quote!(options),
                    ty: parse_quote!(Option<crate::result_types::CollectionOptionsInput>),
                    field: parse_quote!("options"),
                    value: parse_quote!(options),
                },
                Input::Jid {
                    binding: parse_quote!(target),
                    value: parse_quote!(jid),
                },
                Input::Codec(InputCodec::DefaultOverlay {
                    binding: parse_quote!(opts),
                    input: parse_quote!(options),
                    ty: parse_quote!(whatsapp_rust::features::CollectionOptions),
                    optional: vec![
                        (
                            parse_quote!(collection_limit),
                            parse_quote!(collection_limit),
                        ),
                        (parse_quote!(item_limit), parse_quote!(item_limit)),
                        (parse_quote!(image_width), parse_quote!(image_width)),
                        (parse_quote!(image_height), parse_quote!(image_height)),
                    ],
                    direct: vec![(parse_quote!(after), parse_quote!(after))],
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                let business = client.business();
                let business = match input.catalog_visitor_token.as_deref() {
                    Some(token) => business.with_catalog_visitor_token(token),
                    None => business,
                };
                business.get_collections(&target, &opts).await
            }),
            output: ReturnAdapter::Dto {
                projection: Projection::Collections,
                envelope: Envelope::Value,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// Apply a delta to the account's own business profile.
                ///
                /// Omitted fields are left untouched; an empty value clears one. The core
                /// rejects a delta with nothing set.
                #[wasm_bindgen(js_name = updateBusinessProfile)]
            )),
            signature: parse_quote!(
                async fn update_business_profile(
                    &self,
                    #[wasm_bindgen(unchecked_param_type = "BusinessProfileUpdateInput")] update: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Decode {
                    binding: parse_quote!(update),
                    ty: parse_quote!(crate::result_types::BusinessProfileUpdateInput),
                    field: parse_quote!("update"),
                    value: parse_quote!(update),
                },
                Input::Preparation(Preparation::BusinessProfile),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(client.business().update_profile(&delta)),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Point the business profile at an already-uploaded cover photo.
                ///
                /// Takes the `biz-cover-photo` upload receipt, not image bytes. **No
                /// consumer can produce that receipt today**: the core's upload pipeline
                /// requires `url` + `direct_path`, and the cover-photo endpoint returns
                /// `fbid`/`meta_hmac`/`ts` instead, so the upload leg does not exist. The
                /// protocol side is complete, and this is here for when it does.
                #[wasm_bindgen(js_name = setBusinessCoverPhoto)]
            )),
            signature: parse_quote!(
                async fn set_business_cover_photo(
                    &self,
                    #[wasm_bindgen(unchecked_param_type = "CoverPhotoUploadInput")] upload: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Decode {
                    binding: parse_quote!(upload),
                    ty: parse_quote!(crate::result_types::CoverPhotoUploadInput),
                    field: parse_quote!("upload"),
                    value: parse_quote!(upload),
                },
                Input::Codec(InputCodec::Scalar {
                    binding: parse_quote!(timestamp),
                    value: parse_quote!(upload.timestamp),
                    ty: parse_quote!(i64),
                    field: parse_quote!("timestamp"),
                    prefix: Some(parse_quote!("must be the upload's ts: ")),
                    optional: false,
                }),
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::Await,
            admission: Admission::Online,
            call: parse_quote!(client.business().set_cover_photo(
                wacore::iq::business::CoverPhotoUpload {
                    id: upload.id,
                    token: upload.token,
                    timestamp,
                }
            )),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// List the linked business agents in the synced assignment directory.
                ///
                /// Soft-deleted agents stay listed until a hard removal syncs.
                /// Reads reflect the synced regular collection state.
                #[wasm_bindgen(js_name = getBusinessAgents)]
            )),
            signature: parse_quote!(
                async fn get_business_agents(
                    &self,
                ) -> Result<Vec<Ts<crate::result_types::BusinessAgentResult>>, crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.chat_assignments().agents()),
            output: ReturnAdapter::Dto {
                projection: Projection::BusinessAgent,
                envelope: Envelope::List,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// The agent a chat is assigned to, if the assignment and the
                /// agent record have both synced.
                #[wasm_bindgen(js_name = getAssignedAgent)]
            )),
            signature: parse_quote!(
                async fn get_assigned_agent(
                    &self,
                    jid: &str,
                ) -> Result<Option<Ts<crate::result_types::BusinessAgentResult>>, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(target),
                value: parse_quote!(jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.chat_assignments().assigned_agent(&target)),
            output: ReturnAdapter::Dto {
                projection: Projection::BusinessAgent,
                envelope: Envelope::Optional,
            },
        },
        Operation {
            attributes: attributes(quote!(
                /// The chat JIDs assigned to one agent, in lexical order.
                /// An unknown agent id returns an empty list.
                #[wasm_bindgen(js_name = getAssignedChats)]
            )),
            signature: parse_quote!(
                async fn get_assigned_chats(
                    &self,
                    agent_id: &str,
                ) -> Result<Vec<String>, crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .chat_assignments()
                    .assigned_chats(agent_id)
                    .await
                    .map(|chats| chats.into_iter().map(|jid| jid.to_string()).collect())
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Assign a chat to a linked business agent by agent id.
                ///
                /// Sends the assignment patch through the regular app-state
                /// collection. The caller supplies the canonical chat address
                /// (its LID when known); this operation does not resolve it.
                #[wasm_bindgen(js_name = assignChat)]
            )),
            signature: parse_quote!(
                async fn assign_chat(
                    &self,
                    jid: &str,
                    agent_id: &str,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(target),
                value: parse_quote!(jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.chat_assignments().assign_chat(&target, agent_id)),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Clear a chat assignment by sending an empty agent id.
                /// This is a set with an explicitly empty value, not a removal.
                #[wasm_bindgen(js_name = unassignChat)]
            )),
            signature: parse_quote!(
                async fn unassign_chat(
                    &self,
                    jid: &str,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(target),
                value: parse_quote!(jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(client.chat_assignments().unassign_chat(&target)),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// List linked business agents only from a complete synced
                /// snapshot. `complete` false means the regular collection
                /// has not finished one and `agents` must not be read as
                /// the directory.
                #[wasm_bindgen(js_name = getBusinessAgentsIfComplete)]
            )),
            signature: parse_quote!(
                async fn get_business_agents_if_complete(
                    &self,
                ) -> Result<Ts<crate::result_types::BusinessAgentsIfCompleteResult>, crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .chat_assignments()
                    .agents_if_complete()
                    .await
                    .map(|agents| match agents {
                        Some(agents) => crate::result_types::BusinessAgentsIfCompleteResult {
                            complete: true,
                            agents: agents
                                .iter()
                                .map(crate::result_types::project_business_agent)
                                .collect(),
                        },
                        None => crate::result_types::BusinessAgentsIfCompleteResult {
                            complete: false,
                            agents: Vec::new(),
                        },
                    })
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// The agent assigned to a chat, only from a complete synced
                /// snapshot. `complete` false never carries an agent.
                #[wasm_bindgen(js_name = getAssignedAgentIfComplete)]
            )),
            signature: parse_quote!(
                async fn get_assigned_agent_if_complete(
                    &self,
                    jid: &str,
                ) -> Result<Ts<crate::result_types::AssignedAgentIfCompleteResult>, crate::errors::BridgeError>
            ),
            inputs: vec![Input::Jid {
                binding: parse_quote!(target),
                value: parse_quote!(jid),
            }],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .chat_assignments()
                    .assigned_agent_if_complete(&target)
                    .await
                    .map(|agent| match agent {
                        Some(agent) => crate::result_types::AssignedAgentIfCompleteResult {
                            complete: true,
                            agent: agent
                                .as_ref()
                                .map(crate::result_types::project_business_agent),
                        },
                        None => crate::result_types::AssignedAgentIfCompleteResult {
                            complete: false,
                            agent: None,
                        },
                    })
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Chat JIDs assigned to one agent, only from a complete
                /// synced snapshot. `complete` false never carries chats.
                #[wasm_bindgen(js_name = getAssignedChatsIfComplete)]
            )),
            signature: parse_quote!(
                async fn get_assigned_chats_if_complete(
                    &self,
                    agent_id: &str,
                ) -> Result<Ts<crate::result_types::AssignedChatsIfCompleteResult>, crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .chat_assignments()
                    .assigned_chats_if_complete(agent_id)
                    .await
                    .map(|chats| match chats {
                        Some(chats) => crate::result_types::AssignedChatsIfCompleteResult {
                            complete: true,
                            chats: chats.into_iter().map(|jid| jid.to_string()).collect(),
                        },
                        None => crate::result_types::AssignedChatsIfCompleteResult {
                            complete: false,
                            chats: Vec::new(),
                        },
                    })
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Replay the regular app-state collection from the
                /// beginning so assignment reads can complete. Concurrent
                /// resyncs coalesce in the core sync machinery.
                #[wasm_bindgen(js_name = syncChatAssignments)]
            )),
            signature: parse_quote!(
                async fn sync_chat_assignments(
                    &self,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .resync_app_state_collection(
                        whatsapp_rust::wacore::appstate::schemas::WAPatchName::Regular,
                    )
                    .await
                    .map(|_| ())
            }),
            output: ReturnAdapter::MapError,
        },
    ]
}
