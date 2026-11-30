use std::cell::RefCell;

use exports::sunbird::plugin::ui_handler;
use sunbird::plugin::{
   discord_write::command,
   json::Value,
   log::{
      Level,
      write,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Slot,
      mount,
   },
};

#[derive(sunbird_sdk::ToJson)]
struct Args {
   guild_ids: Vec<String>,
}

thread_local! {
   static BUTTON: RefCell<Option<Mounted>> = const { RefCell::new(None) };
}

fn look() -> Component {
   Component::Button(Button {
      label:    "Read All".to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   })
}

async fn unread_servers() -> Result<Vec<String>, String> {
   let raw = command("list_unread_channels".to_owned(), "{}".to_owned()).await?;
   let value = Value::parse(&raw).ok_or("unread channels are not JSON")?;
   let mut servers = Vec::new();
   for entry in value.items() {
      if let Some(guild_id) = entry.get("guild_id").and_then(|id| id.text())
         && !servers.iter().any(|id| id == &guild_id)
      {
         servers.push(guild_id);
      }
   }
   Ok(servers)
}

async fn read_all() {
   let guild_ids = match unread_servers().await {
      Ok(ids) => ids,
      Err(err) => {
         write(Level::Warn, &format!("read-all: {err}"));
         return;
      },
   };
   if guild_ids.is_empty() {
      return;
   }
   let args = Args { guild_ids }.to_json();
   if let Err(err) = command("ack_guilds".to_owned(), args).await {
      write(Level::Warn, &format!("read-all: {err}"));
   }
}

struct ReadAll;

#[sunbird_sdk::plugin(
   grants: [discord_write],
   description: "Adds a button under Home in the server list that marks every server as read (Desktop)",
   version: "1.0.0",
   author: "acasamit",
)]
impl Plugin for ReadAll {
   async fn init() -> Result<(), String> {
      let node = Node::create(0, &look())?;
      match mount(Slot::ServerList, &node) {
         Ok(mounted) => BUTTON.set(Some(mounted)),
         Err(err) => {
            write(
               Level::Info,
               &format!("read-all: no server list button: {}", err.name()),
            )
         },
      }
      Ok(())
   }

   async fn ui_event(_tag: u32, event: ui_handler::Event, _place: sunbird::plugin::types::Place) {
      if let ui_handler::Event::Press = event {
         read_all().await;
      }
   }
}
