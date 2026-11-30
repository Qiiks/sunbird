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

struct Host<'a>(&'a str);

impl Host<'_> {
   fn lower(&self) -> String {
      self.0.to_ascii_lowercase()
   }

   fn bare(&self) -> String {
      let lower = self.lower();
      lower
         .strip_prefix("www.")
         .or_else(|| lower.strip_prefix("m."))
         .or_else(|| lower.strip_prefix("mobile."))
         .unwrap_or(&lower)
         .to_owned()
   }

   fn strip_prefixes(&self, prefixes: &[&str]) -> Option<(String, String)> {
      let lower = self.lower();
      for prefix in prefixes {
         if let Some(rest) = lower.strip_prefix(prefix) {
            return Some((rest.to_owned(), (*prefix).to_owned()));
         }
      }
      None
   }

   fn twitter(&self) -> bool {
      let lower = self.lower();
      let bare = lower
         .strip_prefix("www.")
         .or_else(|| lower.strip_prefix("mobile."))
         .unwrap_or(&lower);
      matches!(bare, "twitter.com" | "x.com")
   }

   fn instagram(&self) -> bool {
      let lower = self.lower();
      let bare = lower
         .strip_prefix("www.")
         .or_else(|| lower.strip_prefix("m."))
         .unwrap_or(&lower);
      bare == "instagram.com"
   }

   fn tiktok_prefix(&self) -> Option<String> {
      self
         .strip_prefixes(&["www.", "m.", "vm.", "vt."])
         .filter(|(rest, _)| rest == "tiktok.com")
         .map(|(_, prefix)| prefix)
   }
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

struct Rules(Vec<(String, String)>);

impl Rules {
   fn parse(raw: &str) -> Self {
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
      Self(rules)
   }

   fn rewrite(&self, host: &Host) -> Option<String> {
      let lower = host.lower();
      let bare = host.bare();
      for (from, to) in &self.0 {
         if lower == *from || bare == *from {
            return Some(to.clone());
         }
      }
      None
   }
}

fn settings_text(key: &str) -> String {
   match settings::get(key) {
      Value::Text(text) => text,
      _ => String::new(),
   }
}

fn settings_text_or(key: &str, default: &str) -> String {
   match settings::get(key) {
      Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn settings_switch(key: &str, default: bool) -> bool {
   match settings::get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn rewrite_host(host: &Host, rules: &Rules) -> Option<String> {
   if settings_switch("twitter", true) && host.twitter() {
      let custom = settings_text("customTwitterDomain");
      let preset = settings_text_or("twitterDomain", TWITTER_FALLBACK);
      return Some(pick_domain(&custom, &preset, TWITTER_FALLBACK));
   }
   if settings_switch("instagram", true) && host.instagram() {
      let custom = settings_text("customInstagramDomain");
      let preset = settings_text_or("instagramDomain", INSTAGRAM_FALLBACK);
      return Some(pick_domain(&custom, &preset, INSTAGRAM_FALLBACK));
   }
   if settings_switch("tiktok", true)
      && let Some(prefix) = host.tiktok_prefix()
   {
      let custom = settings_text("customTiktokDomain");
      let preset = settings_text_or("tiktokDomain", TIKTOK_FALLBACK);
      let target = pick_domain(&custom, &preset, TIKTOK_FALLBACK);
      return Some(format!("{prefix}{target}"));
   }
   rules.rewrite(host)
}

fn fix_text(text: &str) -> Option<String> {
   let rules = Rules::parse(&settings_text("customRules"));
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
      let next = rewrite_host(&Host(host), &rules);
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
