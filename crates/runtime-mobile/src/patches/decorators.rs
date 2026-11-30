//! Wasm plugins' decorators as contributions, drawn where JS plugins' are.

use std::{
   collections::HashMap,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use phoenix_runtime::{
   Decoration,
   WasmDecorator,
};

use crate::patches::{
   Contribution,
   ContributionId,
   Outcome,
   Place,
   Rendered,
   add,
   remove,
   targets::Target,
   update,
   update_user,
};

/// The contribution standing in for each wasm decorator.
static CONTRIBUTIONS: LazyLock<Mutex<HashMap<u64, ContributionId>>> =
   LazyLock::new(Mutex::default);

fn contributions() -> MutexGuard<'static, HashMap<u64, ContributionId>> {
   CONTRIBUTIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where phones draw `decoration`, if they do.
const fn target(decoration: Decoration) -> Option<Target> {
   match decoration {
      Decoration::MessageContent => Some(Target::Content),
      Decoration::MessageHeader => Some(Target::Timestamp),
      Decoration::MemberName => Some(Target::Member),
      Decoration::AuthorName => Some(Target::Author),
      Decoration::ChannelStart | Decoration::ChannelEnd | Decoration::ServerTooltip => None,
   }
}

pub fn added(decorator: &WasmDecorator) {
   let Some(target) = target(decorator.decoration) else {
      return;
   };
   let id = ContributionId::next();
   contributions().insert(decorator.id, id);
   add(Contribution {
      id,
      plugin: decorator.plugin.clone(),
      target,
      label: String::new(),
      icon: None,
      tint: None,
      danger: false,
      priority: decorator.priority,
      conditional: false,
   });
}

pub fn removed(decorator: &WasmDecorator) {
   let id = contributions().remove(&decorator.id);
   if let Some(id) = id {
      remove(id);
   }
}

pub fn redecorate(decorator: &WasmDecorator, item: Option<u64>) {
   let Some(id) = contributions().get(&decorator.id).copied() else {
      return;
   };
   match (decorator.decoration, item) {
      (Decoration::MemberName | Decoration::AuthorName, Some(user)) => {
         update_user(id, &user.to_string());
      },
      (_, item) => update(id, item.map(|message| Place::Message(message.to_string()))),
   }
}

/// What the wasm decorator behind `contribution` draws for item `id`, or
/// `None` when a JS plugin owns the contribution.
pub fn render(contribution: ContributionId, id: &str) -> Option<Outcome> {
   let decorator = contributions()
      .iter()
      .find(|(_, known)| **known == contribution)
      .map(|(decorator, _)| *decorator)?;
   let rendered = id
      .parse()
      .ok()
      .and_then(|id| phoenix_runtime::wasm_decorate_with(decorator, id))
      .map(|rendered| {
         Rendered {
            text:  rendered.text,
            color: rendered.color.map(i64::from),
            tint:  rendered.tint.map(i64::from),
            icons: rendered.icons.into_iter().filter_map(|icon| icon.uri).collect(),
         }
      });
   Some(Outcome::Text(rendered))
}
