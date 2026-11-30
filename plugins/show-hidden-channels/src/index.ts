import { compute, has, type Guild, type Member, type Overwrite } from "./permissions";

// Equicord's ShowHiddenChannels renders hidden channels in the channel list.
// Phoenix keeps its own channel list, so this port detects the channels the
// account cannot view from the cache, lists them on demand, and shows what
// Discord still sends for them.

const CONNECT = 20;
const VIEW_CHANNEL = 10;
const VOICE = [2, 13];
const THREADS = [10, 11, 12];
const CATEGORY = 4;

interface Channel {
  id?: string;
  name?: string;
  type?: number;
  parent_id?: string | null;
  position?: number;
  rate_limit_per_user?: number;
  bitrate?: number;
  rtc_region?: string | null;
  video_quality_mode?: number;
  default_auto_archive_duration?: number;
  default_forum_layout?: number;
  default_sort_order?: number;
  nsfw?: boolean;
  topic?: string | null;
}

const pad = (id: string) => id.padStart(20, "0");
const unpad = (key: string) => key.replace(/^0+/, "");

const hidden = new Set<string>();

async function row<T>(table: string, key: string) {
  const rows = await phoenix.stores
    .sql<{ v: string }>(`SELECT CAST(v AS TEXT) AS v FROM ${table} WHERE k = ? LIMIT 1`, key)
    .catch(() => []);
  if (!rows[0]) return undefined;
  try {
    return JSON.parse(rows[0].v) as T;
  } catch {
    return undefined;
  }
}

async function guildOf(channelId: string) {
  const rows = await phoenix.stores
    .sql<{ k: string }>(
      "SELECT k FROM channels WHERE k LIKE ? UNION ALL SELECT k FROM channel_stubs WHERE k LIKE ? LIMIT 1",
      `%:${pad(channelId)}`,
      `%:${pad(channelId)}`,
    )
    .catch(() => []);
  const guildId = rows[0] ? unpad(rows[0].k.split(":")[0]) : undefined;
  return guildId || undefined;
}

async function channelRows(guildId: string) {
  const rows = await phoenix.stores
    .sql<{ k: string; v: string }>(
      "SELECT k, CAST(v AS TEXT) AS v FROM channels WHERE k LIKE ?" +
        " UNION ALL SELECT k, CAST(v AS TEXT) AS v FROM channel_stubs WHERE k LIKE ?",
      `${pad(guildId)}:%`,
      `${pad(guildId)}:%`,
    )
    .catch(() => []);
  const channels = new Map<string, Channel>();
  for (const { k, v } of rows) {
    const id = unpad(k.split(":")[1] ?? "");
    if (!id || channels.has(id)) continue;
    try {
      const parsed = JSON.parse(v) as Channel & { properties?: Channel };
      channels.set(id, { ...parsed.properties, ...parsed, id });
    } catch {}
  }
  return channels;
}

async function overwriteRows(guildId: string) {
  const rows = await phoenix.stores
    .sql<{ k: string; v: string }>(
      "SELECT k, CAST(v AS TEXT) AS v FROM channel_overwrites WHERE k LIKE ?",
      `${pad(guildId)}:%`,
    )
    .catch(() => []);
  const map = new Map<string, Overwrite[]>();
  for (const { k, v } of rows) {
    try {
      map.set(unpad(k.split(":")[1] ?? ""), JSON.parse(v) as Overwrite[]);
    } catch {}
  }
  return map;
}

function hiddenIn(guildId: string, userId: string, guild: Guild, member: Member, channels: Map<string, Channel>, overwrites: Map<string, Overwrite[]>) {
  const now = Date.now();
  const out: { id: string; channel: Channel }[] = [];
  for (const [id, channel] of channels) {
    const type = channel.type ?? 0;
    if (type === CATEGORY || THREADS.includes(type)) continue;
    const permissions = compute({ guildId, userId, guild, member, overwrites: overwrites.get(id) ?? [], now });
    if (permissions.all) continue;
    const bit = VOICE.includes(type) ? CONNECT : VIEW_CHANNEL;
    if (!has(permissions.channel?.value ?? permissions.server.value, bit)) out.push({ id, channel });
  }
  return out.sort((a, b) => (a.channel.position ?? 0) - (b.channel.position ?? 0));
}

function metadata(id: string, channel: Channel) {
  const lines = [`id: ${id}`];
  const fields: [string, unknown][] = [
    ["name", channel.name],
    ["type", channel.type],
    ["parent", channel.parent_id],
    ["position", channel.position],
    ["slowmode", channel.rate_limit_per_user],
    ["bitrate", channel.bitrate],
    ["rtc region", channel.rtc_region],
    ["video quality", channel.video_quality_mode],
    ["archive duration", channel.default_auto_archive_duration],
    ["forum layout", channel.default_forum_layout],
    ["sort order", channel.default_sort_order],
    ["nsfw", channel.nsfw],
    ["topic", channel.topic],
  ];
  for (const [label, value] of fields) {
    if (value === undefined || value === null || value === "") continue;
    lines.push(`${label}: ${String(value)}`);
  }
  return lines.join("\n");
}

function showChannel(id: string, channel: Channel) {
  phoenix.ui.openPage({
    title: channel.name ?? "Hidden channel",
    sections: [
      {
        type: "text",
        text: "Discord sends no messages or members for a channel this account cannot view. These are the fields still known.",
      },
      { type: "code", text: metadata(id, channel), monospace: true },
    ],
  });
}

async function openHidden(ctx: Phoenix.UiContext) {
  const guildId = ctx.channelId ? await guildOf(ctx.channelId) : undefined;
  if (!guildId) {
    phoenix.ui.toast("Open a server channel first");
    return;
  }
  const guild = await row<Guild>("guilds", pad(guildId));
  const userId = ctx.currentUserId;
  if (!guild) {
    phoenix.ui.toast("This server is not in the cache");
    return;
  }
  if (!userId) {
    phoenix.ui.toast("Not signed in yet");
    return;
  }
  const member = await row<Member>("members", `${pad(guildId)}:${pad(userId)}`);
  if (!member) {
    phoenix.ui.toast("Open the member list first so this member is cached");
    return;
  }
  const channels = await channelRows(guildId);
  const overwrites = await overwriteRows(guildId);
  const found = hiddenIn(guildId, userId, guild, member, channels, overwrites);
  hidden.clear();
  for (const { id } of found) hidden.add(id);
  const sections: Phoenix.PageSection[] = [
    {
      type: "text",
      text:
        found.length === 0
          ? "Every channel in this server is visible to this account."
          : `${found.length} ${found.length === 1 ? "channel is" : "channels are"} hidden from this account. Channel rows stay in Phoenix's list, so this page is where they show.`,
    },
  ];
  if (found.length > 0) {
    sections.push({
      type: "code",
      text: found.map(({ id, channel }) => `${(channel.name ?? id).padEnd(24)} ${id}`).join("\n"),
      monospace: true,
    });
    sections.push({
      type: "buttons",
      buttons: found.slice(0, 20).map(({ id, channel }) => ({
        label: channel.name ?? id,
        onPress: () => showChannel(id, channel),
      })),
    });
  }
  phoenix.ui.openPage({ title: "Hidden channels", sections });
}

phoenix.commands.register({
  name: "hidden",
  description: "List the channels this account cannot view in this server",
  icon: "res://ic_mana_chat_eye",
  execute(_args, ctx) {
    void openHidden(ctx);
  },
});

phoenix.discord.onRequest({ method: "GET", pathPrefix: "/channels/", pathSuffix: "/messages" }, (req) => {
  const id = req.path.split("?")[0].split("/")[2];
  if (id && hidden.has(id)) return false;
});
