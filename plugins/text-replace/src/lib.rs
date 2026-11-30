use std::cell::RefCell;

use exports::sunbird::plugin::messages_handler;
use regex_lite::Regex;
use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
   storage,
   types::Place,
   ui::toast,
};

sunbird_sdk::plugin! {
   plugin: TextReplace,
   grants: [messages],
   description: "Rewrites your outgoing messages by find and replace rules",
   version: "0.2.0",
   author: "amaanq",
}

const KEY: &str = "rules";

fn escape_literal(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   for ch in text.chars() {
      if matches!(
         ch,
         '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
      ) {
         out.push('\\');
      }
      out.push(ch);
   }
   out
}

fn regex_form(find: &str) -> Option<(&str, &str)> {
   let rest = find.strip_prefix('/')?;
   let at = rest.rfind('/')?;
   let flags = &rest[at + 1..];
   if !flags.chars().all(|flag| flag.is_ascii_lowercase()) {
      return None;
   }
   Some((&rest[..at], flags))
}

#[derive(Clone)]
struct Rule {
   replace: String,
   regex:   Option<Regex>,
   global:  bool,
   error:   Option<String>,
}

fn compile(find: &str, replace: &str) -> Rule {
   let (source, flags) = match regex_form(find) {
      Some((source, flags)) => (source.to_owned(), flags.to_owned()),
      None => (escape_literal(find), "g".to_owned()),
   };
   let mut inline = String::new();
   let mut global = false;
   for flag in flags.chars() {
      match flag {
         'g' => global = true,
         'i' => inline.push_str("(?i)"),
         'm' => inline.push_str("(?m)"),
         's' => inline.push_str("(?s)"),
         _ => {
            return Rule {
               replace: replace.to_owned(),
               regex:   None,
               global:  false,
               error:   Some(format!("invalid flag '{flag}'")),
            };
         },
      }
   }
   let pattern = format!("{inline}{source}");
   match Regex::new(&pattern) {
      Ok(regex) => {
         Rule {
            replace: replace.to_owned(),
            regex: Some(regex),
            global,
            error: None,
         }
      },
      Err(error) => {
         Rule {
            replace: replace.to_owned(),
            regex:   None,
            global:  false,
            error:   Some(error.to_string()),
         }
      },
   }
}

fn parse(text: &str) -> Vec<Rule> {
   let mut rules = Vec::new();
   for line in text.split('\n') {
      if !line.trim().is_empty() {
         let at = line.rfind("=>");
         if let Some(at) = at {
            rules.push(compile(line[..at].trim(), &line[at + 2..]));
         }
      }
   }
   rules
}

fn apply_template(
   template: &str,
   text: &str,
   start: usize,
   end: usize,
   groups: &[Option<(usize, usize)>],
) -> String {
   let mut out = String::with_capacity(template.len());
   let mut rest = template;
   while let Some(at) = rest.find('$') {
      out.push_str(&rest[..at]);
      rest = &rest[at + 1..];
      if let Some(rest2) = rest.strip_prefix('&') {
         out.push_str(&text[start..end]);
         rest = rest2;
      } else if let Some(rest2) = rest.strip_prefix('`') {
         out.push_str(&text[..start]);
         rest = rest2;
      } else if let Some(rest2) = rest.strip_prefix('\'') {
         out.push_str(&text[end..]);
         rest = rest2;
      } else if let Some(rest2) = rest.strip_prefix('$') {
         out.push('$');
         rest = rest2;
      } else {
         let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
         if digits.is_empty() {
            out.push('$');
            out.push_str(rest);
            return out;
         }
         let index: usize = digits.parse().unwrap_or(usize::MAX);
         let Some(Some((gstart, gend))) = groups.get(index - 1) else {
            out.push_str(&digits);
            rest = &rest[digits.len()..];
            continue;
         };
         out.push_str(&text[*gstart..*gend]);
         rest = &rest[digits.len()..];
      }
   }
   out.push_str(rest);
   out
}

fn apply(rule: &Rule, text: &str) -> Option<String> {
   let regex = rule.regex.as_ref()?;
   let mut out = String::with_capacity(text.len());
   let mut pos = 0;
   for captures in regex.captures_iter(text) {
      let Some(whole) = captures.get(0) else {
         continue;
      };
      let (start, end) = (whole.start(), whole.end());
      let groups: Vec<Option<(usize, usize)>> = (1..=captures.len())
         .map(|index| {
            captures
               .get(index)
               .map(|group| (group.start(), group.end()))
         })
         .collect();
      out.push_str(&text[pos..start]);
      out.push_str(&apply_template(&rule.replace, text, start, end, &groups));
      pos = end;
      if !rule.global {
         out.push_str(&text[pos..]);
         return Some(out);
      }
   }
   out.push_str(&text[pos..]);
   Some(out)
}

struct Hooks {
   _send: SendHook,
}

thread_local! {
   static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
   static RULES: RefCell<Vec<Rule>> = const { RefCell::new(Vec::new()) };
}

struct TextReplace;

impl Plugin for TextReplace {
   async fn init() -> Result<(), String> {
      let saved = storage::get(KEY)
         .and_then(|json| serde_json::from_str::<String>(&json).ok())
         .unwrap_or_default();
      settings::define(&[Spec {
         key:         KEY.to_owned(),
         title:       "Rules".to_owned(),
         description: Some(
            "One per line, find=>replace. A find of /pattern/flags is a regex.".to_owned(),
         ),
         kind:        Kind::Multiline(saved.clone()),
      }]);
      let rules = match settings::get(KEY) {
         Value::Text(text) => text,
         _ => saved,
      };
      RULES.set(parse(&rules));
      HOOKS.set(Some(Hooks {
         _send: hook_send(0),
      }));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      let rules = RULES.with(|rules| rules.borrow().clone());
      if rules.is_empty() {
         return messages_handler::Verdict::Keep;
      }
      let mut out = text.clone();
      for rule in rules.iter() {
         if let Some(replaced) = apply(rule, &out) {
            out = replaced;
         }
      }
      if out == text {
         messages_handler::Verdict::Keep
      } else {
         messages_handler::Verdict::Replace(out)
      }
   }

   async fn setting_changed(key: String, value: Value) {
      if key == KEY {
         let text = match value {
            Value::Text(text) => text,
            _ => return,
         };
         if let Err(err) = storage::set(KEY, &serde_json::to_string(&text).unwrap_or_default()) {
            write(Level::Warn, &format!("saving {KEY}: {err:?}"));
         }
         let rules = parse(&text);
         let broken = rules.iter().filter(|rule| rule.error.is_some()).count();
         RULES.set(rules);
         if broken > 0 {
            toast(&format!("{broken} rule(s) have an invalid regex"));
         }
      }
   }
}
