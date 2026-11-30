//! `sunbird_sdk::plugin!` sets up a wasm plugin crate:
//!
//! - its world, `sunbird:plugin/base` plus one `with-*` world per grant, so the
//!   component imports exactly the interfaces its grants allow
//! - the bindings for that world, through `wit_bindgen::generate!`
//! - the `sunbird:manifest` custom section the host reads its metadata from
//! - a `Plugin` trait with one method per host call the grants allow, each
//!   doing nothing by default, which the `plugin` type implements
//!
//! ```ignore
//! sunbird_sdk::plugin! {
//!    plugin: ClearUrls,
//!    grants: [rewrite, messages],
//!    description: "Removes tracking parameters from links",
//!    version: "0.2.0",
//!    author: "amaanq",
//! }
//!
//! struct ClearUrls;
//!
//! impl Plugin for ClearUrls {
//!    fn send(_tag: u32, text: String, _place: Place) -> Verdict { ... }
//! }
//! ```

use proc_macro::TokenStream;
use quote::quote;
use serde::Serialize;
use syn::{
   Ident,
   LitBool,
   LitStr,
   Token,
   bracketed,
   parse::{
      Parse,
      ParseStream,
   },
   parse_macro_input,
   punctuated::Punctuated,
};

/// What a grant adds to the plugin's world.
#[derive(Clone, Copy)]
enum Grant {
   Gateway,
   Rewrite,
   DiscordRead,
   DiscordWrite,
   Http,
   Messages,
}

impl Grant {
   fn parse(ident: &Ident) -> syn::Result<Self> {
      match ident.to_string().as_str() {
         "gateway" => Ok(Self::Gateway),
         "rewrite" => Ok(Self::Rewrite),
         "discord_read" => Ok(Self::DiscordRead),
         "discord_write" => Ok(Self::DiscordWrite),
         "http" => Ok(Self::Http),
         "messages" => Ok(Self::Messages),
         _ => {
            Err(syn::Error::new(
               ident.span(),
               "not a grant: gateway, rewrite, discord_read, discord_write, http, messages",
            ))
         },
      }
   }

   const fn world(self) -> &'static str {
      match self {
         Self::Gateway => "with-gateway",
         Self::Rewrite => "with-rewrite",
         Self::DiscordRead => "with-discord-read",
         Self::DiscordWrite => "with-discord-write",
         Self::Http => "with-http",
         Self::Messages => "with-messages",
      }
   }
}

/// The `sunbird:manifest` section's JSON.
#[derive(Default, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Manifest {
   #[serde(skip_serializing_if = "Option::is_none")]
   description: Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   version:     Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   author:      Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   enabled:     Option<bool>,
   /// Shown on the site before installing.
   #[serde(skip_serializing_if = "Option::is_none")]
   warning:     Option<String>,
   /// Kept off the site and out of updates, for dev builds.
   #[serde(skip_serializing_if = "std::ops::Not::not")]
   unlisted:    bool,
   #[serde(skip_serializing_if = "Option::is_none")]
   min_sunbird: Option<String>,
}

struct Plugin {
   grants:   Vec<Grant>,
   manifest: Manifest,
   /// The type implementing the generated `Plugin` trait.
   ty:       syn::Path,
}

impl Parse for Plugin {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let (mut grants, mut manifest, mut ty) = (Vec::new(), Manifest::default(), None);
      while !input.is_empty() {
         let key = input.parse::<Ident>()?;
         input.parse::<Token![:]>()?;
         match key.to_string().as_str() {
            "grants" => {
               let content;
               bracketed!(content in input);
               for ident in Punctuated::<Ident, Token![,]>::parse_terminated(&content)? {
                  grants.push(Grant::parse(&ident)?);
               }
            },
            "description" => manifest.description = Some(input.parse::<LitStr>()?.value()),
            "version" => manifest.version = Some(input.parse::<LitStr>()?.value()),
            "author" => manifest.author = Some(input.parse::<LitStr>()?.value()),
            "min_sunbird" => manifest.min_sunbird = Some(input.parse::<LitStr>()?.value()),
            "warning" => manifest.warning = Some(input.parse::<LitStr>()?.value()),
            "enabled" => manifest.enabled = Some(input.parse::<LitBool>()?.value),
            "unlisted" => manifest.unlisted = input.parse::<LitBool>()?.value,
            "plugin" => ty = Some(input.parse::<syn::Path>()?),
            _ => {
               return Err(syn::Error::new(
                  key.span(),
                  "expected plugin, grants, description, version, author, enabled, warning, \
                   unlisted or min_sunbird",
               ));
            },
         }
         if !input.is_empty() {
            input.parse::<Token![,]>()?;
         }
      }
      let ty = ty
         .ok_or_else(|| input.error("expected `plugin: <type>`, the type implementing `Plugin`"))?;
      Ok(Self {
         grants,
         manifest,
         ty,
      })
   }
}

#[proc_macro]
#[expect(
   clippy::too_many_lines,
   reason = "one template of the glue every plugin gets"
)]
pub fn plugin(input: TokenStream) -> TokenStream {
   let plugin = parse_macro_input!(input as Plugin);
   let includes = plugin
      .grants
      .iter()
      .map(|grant| format!("include sunbird:plugin/{}@0.1.0;", grant.world()))
      .collect::<Vec<_>>()
      .join(" ");
   let world = format!(
      "package sunbird:guest;\nworld plugin {{ include sunbird:plugin/base@0.1.0; {includes} }}"
   );
   let wit = concat!(env!("CARGO_MANIFEST_DIR"), "/../../wit");

   let manifest = match serde_json::to_string(&plugin.manifest) {
      Ok(manifest) => manifest,
      Err(err) => {
         return syn::Error::new(proc_macro2::Span::call_site(), err)
            .into_compile_error()
            .into();
      },
   };
   let bytes = proc_macro2::Literal::byte_string(manifest.as_bytes());
   let length = manifest.len();

   let ty = plugin.ty;
   let has = |grant: fn(Grant) -> bool| plugin.grants.iter().any(|&granted| grant(granted));
   let gateway = has(|grant| matches!(grant, Grant::Gateway | Grant::Rewrite));
   let rewrite = has(|grant| matches!(grant, Grant::Rewrite));
   let discord = has(|grant| matches!(grant, Grant::DiscordRead | Grant::DiscordWrite));
   let write = has(|grant| matches!(grant, Grant::DiscordWrite));
   let messages = has(|grant| matches!(grant, Grant::Messages));

   let handlers = quote!(exports::sunbird::plugin);
   let imports = quote!(sunbird::plugin);
   let mut methods = Vec::new();
   let mut forwards = Vec::new();
   if gateway {
      methods.push(quote! {
         async fn gateway_event(_tag: u32, _payload: &#imports::gateway::Payload) {}
      });
      forwards.push(quote! {
         impl #handlers::gateway_handler::Guest for SunbirdExports {
            async fn on_event(tag: u32, payload: &#imports::gateway::Payload) {
               <#ty as Plugin>::gateway_event(tag, payload).await;
            }
         }
      });
   }
   if rewrite {
      methods.push(quote! {
         fn rewrite(
            _tag: u32,
            _payload: &#imports::gateway::Payload,
         ) -> #handlers::rewrite_handler::Verdict {
            #handlers::rewrite_handler::Verdict::Keep
         }
      });
      forwards.push(quote! {
         impl #handlers::rewrite_handler::Guest for SunbirdExports {
            fn on_event(
               tag: u32,
               payload: &#imports::gateway::Payload,
            ) -> #handlers::rewrite_handler::Verdict {
               <#ty as Plugin>::rewrite(tag, payload)
            }
         }
      });
   }
   if discord {
      methods.push(quote! {
         async fn discord_response(
            _tag: u32,
            _request: #imports::discord::Request,
            _response: #imports::discord::Response,
         ) {
         }
      });
      forwards.push(quote! {
         impl #handlers::discord_handler::Guest for SunbirdExports {
            async fn on_response(
               tag: u32,
               request: #imports::discord::Request,
               response: #imports::discord::Response,
            ) {
               <#ty as Plugin>::discord_response(tag, request, response).await;
            }
         }
      });
   }
   if write {
      methods.push(quote! {
         fn discord_request(
            _tag: u32,
            _request: #imports::discord::Request,
         ) -> #handlers::discord_write_handler::RequestVerdict {
            #handlers::discord_write_handler::RequestVerdict::Keep
         }

         async fn discord_rewrite_response(
            _tag: u32,
            _request: #imports::discord::Request,
            _response: #imports::discord::Response,
         ) -> Option<#imports::discord::Response> {
            None
         }
      });
      forwards.push(quote! {
         impl #handlers::discord_write_handler::Guest for SunbirdExports {
            fn on_request(
               tag: u32,
               request: #imports::discord::Request,
            ) -> #handlers::discord_write_handler::RequestVerdict {
               <#ty as Plugin>::discord_request(tag, request)
            }

            async fn on_response(
               tag: u32,
               request: #imports::discord::Request,
               response: #imports::discord::Response,
            ) -> Option<#imports::discord::Response> {
               <#ty as Plugin>::discord_rewrite_response(tag, request, response).await
            }
         }
      });
   }
   if messages {
      methods.push(quote! {
         fn send(
            _tag: u32,
            _text: String,
            _place: #imports::types::Place,
         ) -> #handlers::messages_handler::Verdict {
            #handlers::messages_handler::Verdict::Keep
         }
      });
      forwards.push(quote! {
         impl #handlers::messages_handler::Guest for SunbirdExports {
            fn on_send(
               tag: u32,
               text: String,
               place: #imports::types::Place,
            ) -> #handlers::messages_handler::Verdict {
               <#ty as Plugin>::send(tag, text, place)
            }
         }
      });
   }

   quote! {
      ::wit_bindgen::generate!({
         inline: #world,
         path: #wit,
         world: "sunbird:guest/plugin",
         generate_all,
      });

      #[unsafe(link_section = "sunbird:manifest")]
      #[used]
      static SUNBIRD_MANIFEST: [u8; #length] = *#bytes;

      /// The calls the host makes into the plugin. Each defaults to doing
      /// nothing, so a plugin implements only the ones it hooks.
      trait Plugin {
         async fn init() -> Result<(), String> {
            Ok(())
         }

         async fn setting_changed(_key: String, _value: #imports::settings::Value) {}

         async fn setting_pressed(_key: String) {}

         async fn ui_event(
            _tag: u32,
            _event: #handlers::ui_handler::Event,
            _place: #imports::types::Place,
         ) {
         }

         fn render(
            _tag: u32,
            _item: #handlers::ui_handler::Item,
         ) -> Option<#imports::ui::Node> {
            None
         }

         /// Only called for a list the plugin made.
         fn render_row(_tag: u32, _index: u32) -> #imports::ui::Node {
            unreachable!("a row of a list the plugin never made")
         }

         async fn command(
            _tag: u32,
            _args: String,
            _place: #imports::types::Place,
         ) -> #handlers::commands_handler::Outcome {
            #handlers::commands_handler::Outcome::None
         }

         #(#methods)*
      }

      struct SunbirdExports;

      impl #handlers::lifecycle::Guest for SunbirdExports {
         async fn init() -> Result<(), String> {
            <#ty as Plugin>::init().await
         }
      }

      impl #handlers::settings_handler::Guest for SunbirdExports {
         async fn on_change(key: String, value: #imports::settings::Value) {
            <#ty as Plugin>::setting_changed(key, value).await;
         }

         async fn on_press(key: String) {
            <#ty as Plugin>::setting_pressed(key).await;
         }
      }

      impl #handlers::ui_handler::Guest for SunbirdExports {
         async fn on_event(
            tag: u32,
            event: #handlers::ui_handler::Event,
            place: #imports::types::Place,
         ) {
            <#ty as Plugin>::ui_event(tag, event, place).await;
         }

         fn render(tag: u32, item: #handlers::ui_handler::Item) -> Option<#imports::ui::Node> {
            <#ty as Plugin>::render(tag, item)
         }

         fn render_row(tag: u32, index: u32) -> #imports::ui::Node {
            <#ty as Plugin>::render_row(tag, index)
         }
      }

      impl #handlers::commands_handler::Guest for SunbirdExports {
         async fn run(
            tag: u32,
            args: String,
            place: #imports::types::Place,
         ) -> #handlers::commands_handler::Outcome {
            <#ty as Plugin>::command(tag, args, place).await
         }
      }

      #(#forwards)*

      export!(SunbirdExports);
   }
   .into()
}
