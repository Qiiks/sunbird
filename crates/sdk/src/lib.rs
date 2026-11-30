//! `sunbird_sdk::plugin!` sets up a wasm plugin crate:
//!
//! - its world, `sunbird:plugin/base` plus one `with-*` world per grant, so the
//!   component imports exactly the interfaces its grants allow
//! - the bindings for that world, through `wit_bindgen::generate!`
//! - the `sunbird:manifest` custom section the host reads its metadata from
//!
//! ```ignore
//! sunbird_sdk::plugin! {
//!    grants: [rewrite, messages],
//!    description: "Removes tracking parameters from links",
//!    version: "0.2.0",
//!    author: "amaanq",
//! }
//! ```
//!
//! The plugin then implements the generated `Guest` traits for its exports and
//! calls `export!` on its type.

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

#[derive(Default)]
struct Plugin {
   grants:   Vec<Grant>,
   manifest: Manifest,
}

impl Parse for Plugin {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let mut plugin = Self::default();
      while !input.is_empty() {
         let manifest = &mut plugin.manifest;
         let key = input.parse::<Ident>()?;
         input.parse::<Token![:]>()?;
         match key.to_string().as_str() {
            "grants" => {
               let content;
               bracketed!(content in input);
               for ident in Punctuated::<Ident, Token![,]>::parse_terminated(&content)? {
                  plugin.grants.push(Grant::parse(&ident)?);
               }
            },
            "description" => manifest.description = Some(input.parse::<LitStr>()?.value()),
            "version" => manifest.version = Some(input.parse::<LitStr>()?.value()),
            "author" => manifest.author = Some(input.parse::<LitStr>()?.value()),
            "min_sunbird" => manifest.min_sunbird = Some(input.parse::<LitStr>()?.value()),
            "warning" => manifest.warning = Some(input.parse::<LitStr>()?.value()),
            "enabled" => manifest.enabled = Some(input.parse::<LitBool>()?.value),
            "unlisted" => manifest.unlisted = input.parse::<LitBool>()?.value,
            _ => {
               return Err(syn::Error::new(
                  key.span(),
                  "expected grants, description, version, author, enabled, warning, unlisted or \
                   min_sunbird",
               ));
            },
         }
         if !input.is_empty() {
            input.parse::<Token![,]>()?;
         }
      }
      Ok(plugin)
   }
}

#[proc_macro]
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
   }
   .into()
}
