use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::discord_write_handler;
use serde_json::{
   Map,
   Value as Json,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   host::now,
};

sunbird_sdk::plugin! {
   plugin: AnonymiseFileNames,
   tags: Hook,
   grants: [discord_write],
   description: "Randomizes filenames of new Discord cloud attachments while keeping their extensions",
   version: "1.1.0",
   author: "sh-ayu, amaanq",
}

#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   Upload,
   Message,
   Edit,
}

thread_local! {
   static SEED: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

struct Rng {
   state: u64,
}

impl Rng {
   fn new() -> Self {
      let state = SEED.with(|seed| {
         let state = seed.get();
         if state == 0 { now() | 1 } else { state }
      });
      Self { state }
   }

   fn next(&mut self) -> u64 {
      let mut x = self.state;
      x ^= x << 13;
      x ^= x >> 7;
      x ^= x << 17;
      self.state = x;
      SEED.with(|seed| seed.set(x));
      x
   }
}

fn base36(mut n: u64) -> String {
   let mut out = String::new();
   loop {
      let digit = (n % 36) as u8;
      out.push(if digit < 10 {
         b'0' + digit
      } else {
         b'a' + digit - 10
      } as char);
      n /= 36;
      if n == 0 {
         break;
      }
   }
   out.chars().rev().collect()
}

/// The `.ext` or `.tar.ext` ending of `filename`, at most 16 alphanumerics.
fn extension(filename: &str) -> Option<&str> {
   let dot = filename.rfind('.')?;
   let tail = &filename[dot + 1..];
   if tail.is_empty() || tail.len() > 16 || !tail.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
      return None;
   }
   let start = filename[..dot]
      .strip_suffix(".tar")
      .or_else(|| filename[..dot].strip_suffix(".TAR"))
      .map_or(dot, str::len);
   Some(&filename[start..])
}

fn anonymise(filename: &str, rng: &mut Rng) -> String {
   let suffix = extension(filename)
      .filter(|suffix| !filename.starts_with(suffix))
      .unwrap_or("");
   let random = format!("{:0>10}", base36(rng.next() % 36u64.pow(10)));
   format!("file-{random}{suffix}")
}

fn alias_pattern(name: &str) -> bool {
   let lower = name.to_ascii_lowercase();
   let Some(rest) = lower.strip_prefix("file-") else {
      return false;
   };
   let Some((id, ext)) = rest.split_once('.') else {
      return rest.len() == 10 && rest.chars().all(|c| c.is_ascii_alphanumeric());
   };
   if id.len() != 10 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
      return false;
   }
   let ext_lower = ext.to_ascii_lowercase();
   let ext_lower = ext_lower.strip_prefix("tar.").unwrap_or(&ext_lower);
   !ext_lower.is_empty()
      && ext_lower.len() <= 16
      && ext_lower.chars().all(|c| c.is_ascii_alphanumeric())
}

fn channel_rest(path: &str) -> Option<(&str, &str)> {
   let rest = path.strip_prefix("/channels/")?;
   let (id, rest) = rest.split_once('/')?;
   if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
      return None;
   }
   Some((id, rest))
}

impl Hook {
   fn matches(self, path: &str) -> bool {
      let Some((_, rest)) = channel_rest(path) else {
         return false;
      };
      match self {
         Hook::Upload => rest == "attachments" || rest.starts_with("attachments?"),
         Hook::Message => rest == "messages" || rest.starts_with("messages?"),
         Hook::Edit => {
            let Some(rest) = rest.strip_prefix("messages/") else {
               return false;
            };
            let Some((mid, rest)) = rest.split_once(['?', '/']) else {
               return false;
            };
            !mid.is_empty()
               && mid.chars().all(|c| c.is_ascii_digit())
               && (rest.is_empty() || rest.starts_with('?'))
         },
      }
   }
}

struct Attachment<'a>(&'a mut Map<String, Json>);

impl Attachment<'_> {
   fn filename(&self) -> Option<&str> {
      self
         .0
         .get("filename")
         .and_then(|filename| filename.as_str())
   }

   fn set_filename(&mut self, filename: &str) {
      self
         .0
         .insert("filename".to_owned(), Json::String(filename.to_owned()));
   }

   fn uploaded_filename(&self) -> Option<&str> {
      self
         .0
         .get("uploaded_filename")
         .and_then(|filename| filename.as_str())
   }

   fn has_title(&self) -> bool {
      self.0.get("title").is_some()
   }

   fn clear_title(&mut self) {
      self.0.remove("title");
   }
}

struct UploadBody(Map<String, Json>);

impl std::fmt::Display for UploadBody {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match serde_json::to_string(&self.0) {
         Ok(text) => f.write_str(&text),
         Err(_) => Err(std::fmt::Error),
      }
   }
}

impl UploadBody {
   fn files_mut(&mut self) -> Vec<Attachment<'_>> {
      match self
         .0
         .get_mut("files")
         .and_then(|files| files.as_array_mut())
      {
         Some(files) => {
            files
               .iter_mut()
               .filter_map(|file| file.as_object_mut().map(Attachment))
               .collect()
         },
         None => Vec::new(),
      }
   }
}

struct MessageBody(Map<String, Json>);

impl std::fmt::Display for MessageBody {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match serde_json::to_string(&self.0) {
         Ok(text) => f.write_str(&text),
         Err(_) => Err(std::fmt::Error),
      }
   }
}

impl MessageBody {
   fn attachments_mut(&mut self) -> Vec<Attachment<'_>> {
      match self
         .0
         .get_mut("attachments")
         .and_then(|attachments| attachments.as_array_mut())
      {
         Some(attachments) => {
            attachments
               .iter_mut()
               .filter_map(|attachment| attachment.as_object_mut().map(Attachment))
               .collect()
         },
         None => Vec::new(),
      }
   }
}

fn anonymise_attachments(body: &mut UploadBody, rng: &mut Rng) -> bool {
   let mut changed = false;
   for mut file in body.files_mut() {
      let Some(filename) = file.filename() else {
         continue;
      };
      if filename.is_empty() {
         continue;
      }
      let new = anonymise(filename, rng);
      file.set_filename(&new);
      changed = true;
   }
   changed
}

fn rename_message_attachments(body: &mut MessageBody) -> bool {
   let mut changed = false;
   for mut attachment in body.attachments_mut() {
      let Some(uploaded) = attachment.uploaded_filename().map(str::to_owned) else {
         continue;
      };
      let Some(filename) = attachment.filename().map(str::to_owned) else {
         continue;
      };
      let Some(name) = uploaded.rsplit('/').next().map(str::to_owned) else {
         continue;
      };
      if !alias_pattern(&name) {
         continue;
      }
      if filename == name && !attachment.has_title() {
         continue;
      }
      attachment.set_filename(&name);
      attachment.clear_title();
      changed = true;
   }
   changed
}

struct AnonymiseFileNames;

impl Plugin for AnonymiseFileNames {
   async fn init() -> Result<(), String> {
      let upload = intercept_requests(Hook::Upload.into(), &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/attachments".to_owned()),
         contains: None,
      });
      let message = intercept_requests(Hook::Message.into(), &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      let edit = intercept_requests(Hook::Edit.into(), &Route {
         method:   Some(Method::Patch),
         prefix:   Some("/channels/".to_owned()),
         suffix:   None,
         contains: Some("/messages/".to_owned()),
      });
      HOOKS.set(vec![upload, message, edit]);
      Ok(())
   }

   fn discord_request(tag: Hook, request: Request) -> discord_write_handler::RequestVerdict {
      let Some(body) = request.body else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      if !tag.matches(&request.path) {
         return discord_write_handler::RequestVerdict::Keep;
      }
      let mut rng = Rng::new();
      match tag {
         Hook::Upload => {
            let Ok(json) = serde_json::from_str::<Json>(&body) else {
               return discord_write_handler::RequestVerdict::Keep;
            };
            let Json::Object(map) = json else {
               return discord_write_handler::RequestVerdict::Keep;
            };
            let mut json = UploadBody(map);
            if anonymise_attachments(&mut json, &mut rng) {
               discord_write_handler::RequestVerdict::Body(json.to_string())
            } else {
               discord_write_handler::RequestVerdict::Keep
            }
         },
         Hook::Message | Hook::Edit => {
            let Ok(json) = serde_json::from_str::<Json>(&body) else {
               return discord_write_handler::RequestVerdict::Keep;
            };
            let Json::Object(map) = json else {
               return discord_write_handler::RequestVerdict::Keep;
            };
            let mut json = MessageBody(map);
            if rename_message_attachments(&mut json) {
               discord_write_handler::RequestVerdict::Body(json.to_string())
            } else {
               discord_write_handler::RequestVerdict::Keep
            }
         },
      }
   }
}
