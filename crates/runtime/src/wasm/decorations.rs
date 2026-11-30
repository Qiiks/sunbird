//! `ui.decorate`: what wasm plugins draw beside Discord's messages, names,
//! channels and server tooltips, asked for per item by the platforms'
//! drawing workers.

use std::sync::{
   Mutex,
   atomic::{
      AtomicU64,
      AtomicUsize,
      Ordering,
   },
};

use wasmtime::component::Resource;

use crate::{
   Decoration,
   Glyph,
   Rendered,
   wasm::{
      Guest,
      bindings::sunbird::plugin::ui,
      host,
      lock,
   },
};

struct Registration {
   id:         u64,
   plugin:     String,
   tag:        u32,
   decoration: Decoration,
   priority:   i32,
}

static REGISTRATIONS: Mutex<Vec<Registration>> = Mutex::new(Vec::new());
/// Registrations per [`Decoration`], read on Discord's render paths without
/// the lock.
static COUNTS: [AtomicUsize; 7] = [const { AtomicUsize::new(0) }; 7];

const fn slot(decoration: Decoration) -> usize {
   match decoration {
      Decoration::MessageContent => 0,
      Decoration::MessageHeader => 1,
      Decoration::MemberName => 2,
      Decoration::AuthorName => 3,
      Decoration::ChannelStart => 4,
      Decoration::ChannelEnd => 5,
      Decoration::ServerTooltip => 6,
   }
}

impl From<ui::Decoration> for Decoration {
   fn from(decoration: ui::Decoration) -> Self {
      match decoration {
         ui::Decoration::MessageContent => Self::MessageContent,
         ui::Decoration::MessageHeader => Self::MessageHeader,
         ui::Decoration::MemberName => Self::MemberName,
         ui::Decoration::AuthorName => Self::AuthorName,
         ui::Decoration::ChannelStart => Self::ChannelStart,
         ui::Decoration::ChannelEnd => Self::ChannelEnd,
         ui::Decoration::ServerTooltip => Self::ServerTooltip,
      }
   }
}

/// A plugin's registration, which it takes down when dropped.
pub struct Decorator {
   id:         u64,
   decoration: Decoration,
}

impl Drop for Decorator {
   fn drop(&mut self) {
      lock(&REGISTRATIONS).retain(|registration| registration.id != self.id);
      COUNTS[slot(self.decoration)].fetch_sub(1, Ordering::AcqRel);
      redecorate(self.decoration, None);
   }
}

fn redecorate(decoration: Decoration, id: Option<u64>) {
   if let Some(platform) = crate::platform() {
      platform.redecorate(decoration, id);
   }
}

impl Guest {
   pub(crate) fn add_decorator(
      &mut self,
      tag: u32,
      decoration: ui::Decoration,
      priority: i32,
   ) -> Result<Resource<Decorator>, ui::UiError> {
      static NEXT: AtomicU64 = AtomicU64::new(1);
      let id = NEXT.fetch_add(1, Ordering::Relaxed);
      let decoration = Decoration::from(decoration);
      let decorator = self
         .table
         .push(Decorator { id, decoration })
         .map_err(|_| ui::UiError::Failed)?;
      lock(&REGISTRATIONS).push(Registration {
         id,
         plugin: self.plugin.name.clone(),
         tag,
         decoration,
         priority,
      });
      COUNTS[slot(decoration)].fetch_add(1, Ordering::AcqRel);
      redecorate(decoration, None);
      Ok(decorator)
   }
}

impl ui::HostDecorator for Guest {
   fn invalidate(&mut self, decorator: Resource<Decorator>, id: Option<u64>) {
      if let Ok(decorator) = self.table.get(&decorator) {
         redecorate(decorator.decoration, id);
      }
   }

   fn drop(&mut self, decorator: Resource<Decorator>) -> wasmtime::Result<()> {
      self.table.delete(decorator)?;
      Ok(())
   }
}

#[must_use]
pub fn active(decoration: Decoration) -> bool {
   COUNTS[slot(decoration)].load(Ordering::Acquire) > 0
}

/// What each plugin decorating at `decoration` draws for `id`, by priority.
#[must_use]
#[expect(
   clippy::needless_collect,
   reason = "plugins may register or drop decorators, so the lock goes before calling them"
)]
pub fn render(decoration: Decoration, id: u64) -> Vec<Rendered> {
   let Some(host) = host() else {
      return Vec::new();
   };
   let registrations = lock(&REGISTRATIONS)
      .iter()
      .filter(|registration| registration.decoration == decoration)
      .map(|registration| {
         (
            registration.plugin.clone(),
            registration.tag,
            registration.priority,
         )
      })
      .collect::<Vec<_>>();
   let mut drawn = registrations
      .into_iter()
      .filter_map(|(name, tag, priority)| {
         let plugin = host.plugin(&name)?;
         let rendered = host.blocking(&plugin, async |accessor, exports| {
            match exports.ui.as_ref() {
               Some(handler) => handler.call_render(accessor, tag, id).await,
               None => Ok(None),
            }
         })??;
         Some(Rendered {
            priority,
            text: rendered.text,
            color: rendered.color,
            tint: rendered.tint,
            icons: rendered.icons.into_iter().map(Glyph::from).collect(),
         })
      })
      .filter(|rendered| {
         !rendered.text.is_empty() || rendered.tint.is_some() || !rendered.icons.is_empty()
      })
      .collect::<Vec<_>>();
   drawn.sort_by_key(|rendered| rendered.priority);
   drawn
}

impl From<ui::Glyph> for Glyph {
   fn from(glyph: ui::Glyph) -> Self {
      let (frames, frame_ms) = match glyph.art {
         ui::GlyphArt::Svg(svg) => (vec![svg], 100),
         ui::GlyphArt::Frames(frames) => (frames.svgs, frames.frame_ms),
      };
      Self {
         frames,
         frame_ms,
         color: glyph.color,
         uri: glyph.uri,
      }
   }
}
