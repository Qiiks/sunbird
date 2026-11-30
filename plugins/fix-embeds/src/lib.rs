use std::cell::RefCell;

use exports::sunbird::plugin::messages_handler;
use sunbird::plugin::{
   messages::{
      SendHook,
      hook_send,
   },
   settings::{
      self,
      Choice,
      Kind,
      Select,
      Spec,
      Value,
   },
   types::Place,
};

sunbird_sdk::plugin! {
   plugin: FixEmbeds,
   grants: [messages],
   description: "Rewrites X/Twitter, Instagram, TikTok, and custom links for working embeds",
   version: "1.3.0",
   author: "cmdr-chara",
}

const TWITTER_FALLBACK: &str = "fixupx.com";
const INSTAGRAM_FALLBACK: &str = "kkinstagram.com";
const TIKTOK_FALLBACK: &str = "tnktok.com";

fn clean_host(value: &str) -> String {
   let trimmed = value.trim();
   let lower = trimmed.to_ascii_lowercase();
   let start = if lower.starts_with("https://") {
      8
   } else if lower.starts_with("http://") {
      7
   } else {
      0
   };
   let rest = &trimmed[start..];
   let cut = rest.find('/').unwrap_or(rest.len());
   rest[..cut].to_owned()
}

fn strip_prefixes(host: &str, prefixes: &[&str]) -> Option<(String, String)> {
   let lower = host.to_ascii_lowercase();
   for prefix in prefixes {
      if let Some(rest) = lower.strip_prefix(prefix) {
         return Some((rest.to_owned(), (*prefix).to_owned()));
      }
   }
   None
}

fn twitter_host(host: &str) -> bool {
   let lower = host.to_ascii_lowercase();
   let bare = lower
      .strip_prefix("www.")
      .or_else(|| lower.strip_prefix("mobile."))
      .unwrap_or(&lower);
   matches!(bare, "twitter.com" | "x.com")
}

fn instagram_host(host: &str) -> bool {
   let lower = host.to_ascii_lowercase();
   let bare = lower
      .strip_prefix("www.")
      .or_else(|| lower.strip_prefix("m."))
      .unwrap_or(&lower);
   bare == "instagram.com"
}

fn tiktok_host(host: &str) -> Option<String> {
   strip_prefixes(host, &["www.", "m.", "vm.", "vt."])
      .filter(|(rest, _)| rest == "tiktok.com")
      .map(|(_, prefix)| prefix)
}

fn pick_domain(custom: &str, preset: &str, fallback: &str) -> String {
   let cleaned = clean_host(custom);
   if !cleaned.is_empty() {
      return cleaned;
   }
   if preset == "custom" {
      fallback.to_owned()
   } else {
      preset.to_owned()
   }
}

fn parse_custom_rules() -> Vec<(String, String)> {
   let raw = match settings::get("customRules") {
      Value::Text(text) => text,
      _ => String::new(),
   };
   let mut rules = Vec::new();
   for part in raw.split(',') {
      let Some((from, to)) = part.split_once('=') else {
         continue;
      };
      let from = clean_host(from).to_ascii_lowercase();
      let to = clean_host(to);
      if !from.is_empty() && !to.is_empty() {
         rules.push((from, to));
      }
   }
   rules
}

fn rewrite_host(host: &str, custom_rules: &[(String, String)]) -> Option<String> {
   let twitter = match settings::get("twitter") {
      Value::Switch(on) => on,
      _ => true,
   };
   let instagram = match settings::get("instagram") {
      Value::Switch(on) => on,
      _ => true,
   };
   let tiktok = match settings::get("tiktok") {
      Value::Switch(on) => on,
      _ => true,
   };

   if twitter && twitter_host(host) {
      let custom = match settings::get("customTwitterDomain") {
         Value::Text(text) => text,
         _ => String::new(),
      };
      let preset = match settings::get("twitterDomain") {
         Value::Text(text) => text,
         _ => TWITTER_FALLBACK.to_owned(),
      };
      return Some(pick_domain(&custom, &preset, TWITTER_FALLBACK));
   }
   if instagram && instagram_host(host) {
      let custom = match settings::get("customInstagramDomain") {
         Value::Text(text) => text,
         _ => String::new(),
      };
      let preset = match settings::get("instagramDomain") {
         Value::Text(text) => text,
         _ => INSTAGRAM_FALLBACK.to_owned(),
      };
      return Some(pick_domain(&custom, &preset, INSTAGRAM_FALLBACK));
   }
   if tiktok && tiktok_host(host).is_some() {
      let custom = match settings::get("customTiktokDomain") {
         Value::Text(text) => text,
         _ => String::new(),
      };
      let preset = match settings::get("tiktokDomain") {
         Value::Text(text) => text,
         _ => TIKTOK_FALLBACK.to_owned(),
      };
      let target = pick_domain(&custom, &preset, TIKTOK_FALLBACK);
      let sub = tiktok_host(host).unwrap_or_default();
      return Some(format!("{sub}{target}"));
   }

   let lower = host.to_ascii_lowercase();
   let bare = lower
      .strip_prefix("www.")
      .or_else(|| lower.strip_prefix("m."))
      .or_else(|| lower.strip_prefix("mobile."))
      .unwrap_or(&lower);
   for (from, to) in custom_rules {
      if lower == *from || bare == *from {
         return Some(to.clone());
      }
   }
   None
}

fn fix_text(text: &str) -> Option<String> {
   let custom_rules = parse_custom_rules();
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   let mut changed = false;
   loop {
      let lower = rest.to_ascii_lowercase();
      let start = [lower.find("http://"), lower.find("https://")]
         .into_iter()
         .flatten()
         .min();
      let Some(start) = start else {
         out.push_str(rest);
         return if changed { Some(out) } else { None };
      };
      out.push_str(&rest[..start]);
      let bytes = rest.as_bytes();
      let mut at = start;
      while at < bytes.len() {
         let byte = bytes[at];
         if byte.is_ascii_whitespace() || matches!(byte, b'<' | b'>' | b'(' | b')') {
            break;
         }
         at += 1;
      }
      let url = &rest[start..at];
      let scheme_end = url.find("://").unwrap_or(0) + 3;
      let host_end = url[scheme_end..]
         .find(['/', '?', '#', ':'])
         .map(|offset| scheme_end + offset)
         .unwrap_or(url.len());
      let host = &url[scheme_end..host_end];
      let next = rewrite_host(host, &custom_rules);
      let new_url = match next {
         Some(next) => url.replacen(host, &next, 1),
         None => url.to_owned(),
      };
      if new_url != url {
         changed = true;
      }
      out.push_str(&new_url);
      rest = &rest[at..];
   }
}

struct Hooks {
   _send: SendHook,
}

thread_local! {
   static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

struct FixEmbeds;

impl Plugin for FixEmbeds {
   async fn init() -> Result<(), String> {
      let select = |options: &[&str], default: &str| {
         Kind::Select(Select {
            options: options
               .iter()
               .map(|value| {
                  Choice {
                     value: value.to_string(),
                     label: value.to_string(),
                  }
               })
               .collect(),
            default: default.to_string(),
         })
      };
      settings::define(&[
         Spec {
            key:         "twitter".to_owned(),
            title:       "X / Twitter".to_owned(),
            description: Some("Rewrite x.com and twitter.com links".to_owned()),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "twitterDomain".to_owned(),
            title:       "X / Twitter mirror".to_owned(),
            description: Some("Preset replacement domain".to_owned()),
            kind:        select(
               &[
                  "fixupx.com",
                  "goyimx.com",
                  "fxtwitter.com",
                  "vxtwitter.com",
                  "custom",
               ],
               "fixupx.com",
            ),
         },
         Spec {
            key:         "customTwitterDomain".to_owned(),
            title:       "Custom X / Twitter domain".to_owned(),
            description: Some("Overrides preset when non-empty (e.g. goyimx.com)".to_owned()),
            kind:        Kind::Text(String::new()),
         },
         Spec {
            key:         "instagram".to_owned(),
            title:       "Instagram".to_owned(),
            description: Some("Rewrite instagram.com links".to_owned()),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "instagramDomain".to_owned(),
            title:       "Instagram mirror".to_owned(),
            description: Some("Preset replacement domain".to_owned()),
            kind:        select(
               &[
                  "kkinstagram.com",
                  "kirkstagram.com",
                  "eeinstagram.com",
                  "vxinstagram.com",
                  "instagramez.com",
                  "custom",
               ],
               "kkinstagram.com",
            ),
         },
         Spec {
            key:         "customInstagramDomain".to_owned(),
            title:       "Custom Instagram domain".to_owned(),
            description: Some("Overrides preset when non-empty".to_owned()),
            kind:        Kind::Text(String::new()),
         },
         Spec {
            key:         "tiktok".to_owned(),
            title:       "TikTok".to_owned(),
            description: Some("Rewrite tiktok.com links".to_owned()),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "tiktokDomain".to_owned(),
            title:       "TikTok mirror".to_owned(),
            description: Some("Preset replacement domain".to_owned()),
            kind:        select(
               &["tnktok.com", "vxtiktok.com", "tfxktok.com", "custom"],
               "tnktok.com",
            ),
         },
         Spec {
            key:         "customTiktokDomain".to_owned(),
            title:       "Custom TikTok domain".to_owned(),
            description: Some("Overrides preset when non-empty".to_owned()),
            kind:        Kind::Text(String::new()),
         },
         Spec {
            key:         "customRules".to_owned(),
            title:       "Custom domain rewrites".to_owned(),
            description: Some(
               "Comma-separated from=to pairs (e.g. reddit.com=rxddit.com, bsky.app=bskx.app)"
                  .to_owned(),
            ),
            kind:        Kind::Text(String::new()),
         },
      ]);
      HOOKS.set(Some(Hooks {
         _send: hook_send(0),
      }));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      if !text.to_ascii_lowercase().contains("http") {
         return messages_handler::Verdict::Keep;
      }
      match fix_text(&text) {
         Some(fixed) => messages_handler::Verdict::Replace(fixed),
         None => messages_handler::Verdict::Keep,
      }
   }
}
