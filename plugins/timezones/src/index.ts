import { ALIASES, ZONES } from "./zones";

// Equicord's Timezones formats with Intl and can call a third-party service.
// QuickJS has no Intl, and the service would send user ids off-device, so this
// port carries the IANA transitions itself and formats from them.

interface Transition {
  at: number;
  offset: number;
  abbr: string;
}

const zones = new Map<string, Transition[]>();
for (const chunk of ZONES.split("|")) {
  const split = chunk.indexOf(":");
  if (split <= 0) continue;
  const list: Transition[] = [];
  for (const row of chunk.slice(split + 1).split(";")) {
    const [at, offset, abbr] = row.split(",");
    const time = Number(at);
    const minutes = Number(offset);
    if (!Number.isFinite(time) || !Number.isFinite(minutes)) continue;
    list.push({ at: time, offset: minutes, abbr: abbr ?? "" });
  }
  if (list.length) zones.set(chunk.slice(0, split), list);
}

const STORED = "zone:";

const storedZone = (userId: string) => phoenix.storage.get<string>(STORED + userId) || undefined;
const resolve = (zone: string) => (zones.has(zone) ? zone : ALIASES[zone]);

/// The id of the signed-in user, from the command context or the store's `me`
/// row when the host leaves it null.
async function signedIn(ctx: Phoenix.UiContext) {
  if (ctx.currentUserId) return ctx.currentUserId;
  const rows = await phoenix.stores
    .sql<{ v: string }>("SELECT CAST(v AS TEXT) AS v FROM meta WHERE k = 'me' LIMIT 1")
    .catch(() => []);
  try {
    const me = JSON.parse(rows[0]?.v ?? "null") as { id?: string | number } | null;
    return me?.id === undefined ? undefined : String(me.id);
  } catch {
    return undefined;
  }
}

function zoneOf(userId: string | null | undefined) {
  if (!userId) return undefined;
  const stored = storedZone(userId);
  return stored ? resolve(stored) : undefined;
}

function clock(zone: string | undefined, at = Date.now()) {
  if (!zone) return undefined;
  const list = zones.get(zone);
  if (!list) return undefined;
  if (at < list[0].at) return `${zone} is outside the table's years`;
  let low = 0;
  let high = list.length - 1;
  while (low < high) {
    const mid = (low + high + 1) >> 1;
    if (list[mid].at <= at) low = mid;
    else high = mid - 1;
  }
  const local = new Date(at + list[low].offset * 60_000);
  const hh = String(local.getUTCHours()).padStart(2, "0");
  const mm = String(local.getUTCMinutes()).padStart(2, "0");
  return `${hh}:${mm} ${list[low].abbr}`;
}

function line(userId: string | null | undefined) {
  const zone = zoneOf(userId);
  const time = clock(zone);
  return time ? `${time} (${zone})` : undefined;
}

// Desktop has no profile sections (`addProfileSection` is a no-op there), so
// the header accessory is the desktop surface.
if (phoenix.platform === "android" || phoenix.platform === "ios") {
  phoenix.ui.addProfileSection({
    title: "Local time",
    render(ctx) {
      const text = line(ctx.userId);
      return text ? { text } : "";
    },
  });
}

phoenix.ui.addMessageAccessory({
  placement: "header",
  render(ctx) {
    const text = line(ctx.message?.author?.id);
    return text ? { text } : null;
  },
});

phoenix.commands.register({
  name: "timezone",
  description: "Set a timezone: /timezone Europe/London, or /timezone <user id> Europe/London",
  icon: "res://ic_mana_paper_clock",
  async execute(args, ctx) {
    const parts = args.trim().split(/\s+/).filter(Boolean);
    const mine = await signedIn(ctx);
    if (parts.length === 0) {
      const zone = zoneOf(mine);
      phoenix.ui.toast(
        zone ? `Your timezone is ${zone} (${clock(zone) ?? "no table data"})` : "No timezone set",
      );
      return;
    }
    const zone = resolve(parts.length > 1 ? parts[1] : parts[0]);
    if (!zone) {
      phoenix.ui.toast(`Unknown timezone ${parts.at(-1)}. Use an IANA name, like Europe/London`);
      return;
    }
    const userId = parts.length > 1 ? parts[0] : mine;
    if (!userId) {
      phoenix.ui.toast("Not signed in yet");
      return;
    }
    phoenix.storage.set(STORED + userId, zone);
    phoenix.ui.toast(
      `Set ${userId === mine ? "your timezone" : userId} to ${zone} (${clock(zone)})`,
    );
  },
});
