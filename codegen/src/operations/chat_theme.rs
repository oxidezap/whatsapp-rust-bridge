use super::*;

pub(super) fn catalog() -> Vec<Operation> {
    vec![
        Operation {
            attributes: attributes(quote!(
                /// Set the shared theme of a DM or group for everyone in it.
                #[wasm_bindgen(js_name = setChatTheme)]
            )),
            signature: parse_quote!(
                async fn set_chat_theme(
                    &self,
                    jid: &str,
                    #[wasm_bindgen(unchecked_param_type = "ChatThemeInput")]
                    theme: JsValue,
                ) -> Result<(), crate::errors::BridgeError>
            ),
            inputs: vec![
                Input::Jid {
                    binding: parse_quote!(target),
                    value: parse_quote!(jid),
                },
                Input::Decode {
                    binding: parse_quote!(theme),
                    ty: parse_quote!(crate::result_types::ChatThemeInput),
                    field: parse_quote!("theme"),
                    value: parse_quote!(theme),
                },
            ],
            boundary: Boundary::AsyncOwned,
            evaluation: Evaluation::AwaitFallible,
            admission: Admission::Online,
            call: parse_quote!(async {
                client
                    .chat_themes()
                    .set(target, theme.into())
                    .await
                    .map(|_| ())
                    .map_err(crate::result_types::chat_theme_bridge_error)
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Ask receivers to drop the chat's shared theme.
                #[wasm_bindgen(js_name = clearChatTheme)]
            )),
            signature: parse_quote!(
                async fn clear_chat_theme(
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
            call: parse_quote!(async {
                client
                    .chat_themes()
                    .clear(target)
                    .await
                    .map(|_| ())
                    .map_err(crate::result_types::chat_theme_bridge_error)
            }),
            output: ReturnAdapter::MapError,
        },
        Operation {
            attributes: attributes(quote!(
                /// Upload an image as the chat's custom wallpaper and set it
                /// as the shared theme, optionally with a color scheme.
                #[wasm_bindgen(js_name = setChatThemeCustomImage)]
            )),
            signature: parse_quote!(
                async fn set_chat_theme_custom_image(
                    &self,
                    jid: &str,
                    image: &[u8],
                    color_scheme_id: Option<String>,
                    dim_level: Option<f64>,
                ) -> Result<(), crate::errors::BridgeError>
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
                    .chat_themes()
                    .set_custom_image(
                        target,
                        image.to_vec(),
                        color_scheme_id,
                        dim_level.map(|level| level as f32),
                    )
                    .await
                    .map(|_| ())
                    .map_err(crate::result_types::chat_theme_bridge_error)
            }),
            output: ReturnAdapter::MapError,
        },
    ]
}
