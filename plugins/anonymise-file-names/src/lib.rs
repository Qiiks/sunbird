use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::discord_write_handler;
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
   grants: [discord_write],
   description: "Randomizes filenames of new Discord cloud attachments while keeping their extensions",
   version: "1.1.0",
   author: "sh-ayu, amaanq",
}

const UPLOAD_TAG: u32 = 0;
const MESSAGE_TAG: u32 = 1;
const EDIT_TAG: u32 = 2;

thread_local! {
   static SEED: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

fn random() -> u64 {
   SEED.with(|seed| {
      let mut x = seed.get();
      if x == 0 {
         x = now() | 1;
      }
      x ^= x << 13;
      x ^= x >> 7;
      x ^= x << 17;
      seed.set(x);
      x
   })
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

fn anonymise(filename: &str) -> String {
   let suffix = extension(filename)
      .filter(|suffix| !filename.starts_with(suffix))
      .unwrap_or("");
   let random = format!("{:0>10}", base36(random() % 36u64.pow(10)));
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

fn upload_path(path: &str) -> bool {
   let Some(rest) = path.strip_prefix("/channels/") else {
      return false;
   };
   let Some((id, rest)) = rest.split_once('/') else {
      return false;
   };
   if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
      return false;
   }
   rest == "attachments" || rest.starts_with("attachments?")
}

fn message_path(path: &str) -> bool {
   let Some(rest) = path.strip_prefix("/channels/") else {
      return false;
   };
   let Some((id, rest)) = rest.split_once('/') else {
      return false;
   };
   if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
      return false;
   }
   rest == "messages" || rest.starts_with("messages?")
}

fn edit_path(path: &str) -> bool {
   let Some(rest) = path.strip_prefix("/channels/") else {
      return false;
   };
   let Some((id, rest)) = rest.split_once('/') else {
      return false;
   };
   if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
      return false;
   }
   let Some(rest) = rest.strip_prefix("messages/") else {
      return false;
   };
   let Some((mid, rest)) = rest.split_once(['?', '/']) else {
      return false;
   };
   !mid.is_empty()
      && mid.chars().all(|c| c.is_ascii_digit())
      && (rest.is_empty() || rest.starts_with('?'))
}

fn anonymise_attachments(body: &mut serde_json::Value) -> bool {
   let Some(files) = body.get_mut("files").and_then(|files| files.as_array_mut()) else {
      return false;
   };
   let mut changed = false;
   for file in files {
      let Some(filename) = file.get("filename").and_then(|f| f.as_str()) else {
         continue;
      };
      if filename.is_empty() {
         continue;
      }
      let new = anonymise(filename);
      if let Some(obj) = file.as_object_mut() {
         obj.insert("filename".to_owned(), serde_json::Value::String(new));
         changed = true;
      }
   }
   changed
}

fn rename_message_attachments(body: &mut serde_json::Value) -> bool {
   let Some(attachments) = body.get_mut("attachments").and_then(|a| a.as_array_mut()) else {
      return false;
   };
   let mut changed = false;
   for attachment in attachments {
      let Some(uploaded) = attachment
         .get("uploaded_filename")
         .and_then(|f| f.as_str())
         .map(str::to_owned)
      else {
         continue;
      };
      let Some(filename) = attachment
         .get("filename")
         .and_then(|f| f.as_str())
         .map(str::to_owned)
      else {
         continue;
      };
      let Some(name) = uploaded.rsplit('/').next().map(str::to_owned) else {
         continue;
      };
      if !alias_pattern(&name) {
         continue;
      }
      if filename == name && attachment.get("title").is_none() {
         continue;
      }
      let Some(obj) = attachment.as_object_mut() else {
         continue;
      };
      obj.insert("filename".to_owned(), serde_json::Value::String(name));
      obj.remove("title");
      changed = true;
   }
   changed
}

struct AnonymiseFileNames;

impl Plugin for AnonymiseFileNames {
   async fn init() -> Result<(), String> {
      let upload = intercept_requests(UPLOAD_TAG, &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/attachments".to_owned()),
         contains: None,
      });
      let message = intercept_requests(MESSAGE_TAG, &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      let edit = intercept_requests(EDIT_TAG, &Route {
         method:   Some(Method::Patch),
         prefix:   Some("/channels/".to_owned()),
         suffix:   None,
         contains: Some("/messages/".to_owned()),
      });
      HOOKS.set(vec![upload, message, edit]);
      Ok(())
   }

   fn discord_request(tag: u32, request: Request) -> discord_write_handler::RequestVerdict {
      let Some(body) = request.body else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&body) else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let changed = match tag {
         UPLOAD_TAG => upload_path(&request.path) && anonymise_attachments(&mut json),
         MESSAGE_TAG => message_path(&request.path) && rename_message_attachments(&mut json),
         EDIT_TAG => edit_path(&request.path) && rename_message_attachments(&mut json),
         _ => false,
      };
      if changed {
         discord_write_handler::RequestVerdict::Body(json.to_string())
      } else {
         discord_write_handler::RequestVerdict::Keep
      }
   }
}
