interface EmojiRef {
  id: string;
  name: string;
  animated: boolean;
}

interface StickerRef {
  id: string;
  name: string;
  format: number;
}

interface Option {
  label: string;
  run?: () => void | Promise<void>;
}

const CUSTOM_EMOJI = /<a?:(\w+):(\d+)>/g;
const MAX_OPTIONS = 20;
const SHOWN_OPTIONS = 10;

const expressions = (message: Phoenix.Message) => {
  const emojis: EmojiRef[] = [];
  const seen = new Set<string>();
  for (const match of message.content.matchAll(CUSTOM_EMOJI)) {
    const id = match[2];
    if (seen.has(id)) continue;
    seen.add(id);
    emojis.push({ id, name: match[1], animated: match[0].startsWith("<a:") });
  }
  const stickers: StickerRef[] = [];
  for (const sticker of message.sticker_items ?? []) {
    stickers.push({ id: sticker.id, name: sticker.name, format: sticker.format_type });
  }
  return { emojis, stickers };
};

let channelGuild: Map<string, string> | undefined;

const loadChannelGuild = async () => {
  const map = new Map<string, string>();
  // Android keeps `guild:channel` keys in `channel_stubs`, Desktop in `channels`;
  // both zero-pad each id to 20 digits. One row per guild keeps this under the
  // stores row limit.
  for (const table of ["channel_stubs", "channels"]) {
    const rows = await phoenix.stores
      .sql<{ g: string; c: string }>(
        `SELECT substr(k, 1, 20) AS g, group_concat(substr(k, 22)) AS c FROM ${table}` +
          " WHERE k NOT LIKE '00000000000000000000:%' GROUP BY 1",
      )
      .catch(() => []);
    for (const { g, c } of rows) for (const id of c.split(",")) map.set(id.replace(/^0+/, ""), g.replace(/^0+/, ""));
  }
  return map;
};

const guildFor = async (ctx: Phoenix.MessageContext) => {
  const direct = (ctx.message as { guild_id?: string } | undefined)?.guild_id;
  if (direct) return direct;
  const channelId = ctx.message?.channel_id ?? ctx.channelId;
  if (!channelId) return undefined;
  if (channelGuild?.has(channelId)) return channelGuild.get(channelId);
  // Reload on a miss: channels can reach the cache after the first lookup.
  channelGuild = await loadChannelGuild();
  return channelGuild.get(channelId);
};

// A message can carry an expression from another server (Nitro users post
// external emojis), and that server owns it, not the message's guild.
const guildOwning = async (kind: "emojis" | "stickers", id: string) => {
  try {
    const rows = await phoenix.stores.sql<{ g: string }>(
      `SELECT k AS g FROM guilds, json_each(json_extract(CAST(v AS TEXT), '$.${kind}')) AS item` +
        " WHERE json_extract(item.value, '$.id') = ? LIMIT 1",
      id,
    );
    if (rows[0]) return rows[0].g.replace(/^0+/, "");
  } catch {
    // Older Android SQLite builds lack json_extract, so parse the rows in JS.
    const rows = await phoenix.stores
      .sql<{ g: string; v: string | null }>("SELECT k AS g, CAST(v AS TEXT) AS v FROM guilds")
      .catch(() => []);
    for (const { g, v } of rows) {
      if (!v) continue;
      try {
        const parsed = JSON.parse(v) as Record<string, { id: string }[] | undefined>;
        if (parsed[kind]?.some((entry) => entry.id === id)) return g.replace(/^0+/, "");
      } catch {}
    }
  }
  return undefined;
};

const remove = async (
  ctx: Phoenix.MessageContext,
  kind: "emojis" | "stickers",
  expression: { id: string; name: string },
) => {
  const guildId = await guildFor(ctx);
  if (!guildId) {
    phoenix.ui.toast("Could not find the server for this message");
    return;
  }
  const picked = await phoenix.ui.choose({
    message: `Delete ${expression.name} from this server?`,
    options: ["Delete", "Cancel"],
  });
  if (picked !== 0) return;
  const response = await phoenix.discord.delete(`/guilds/${guildId}/${kind}/${expression.id}`);
  if (response.ok) {
    phoenix.ui.toast(`Deleted ${expression.name}`);
    return;
  }
  phoenix.ui.toast(
    response.status === 403
      ? "Delete failed: 403, the account needs Manage Expressions"
      : `Delete failed: ${response.status}`,
  );
};

phoenix.ui.addMessageAction({
  label: "Emoji actions",
  icon: "res://ic_mana_puzzle_piece_plus",
  // An uncached message cannot be inspected, so the press reports it instead.
  visible: (ctx) => {
    if (!ctx.message) return true;
    const { emojis, stickers } = expressions(ctx.message);
    return emojis.length > 0 || stickers.length > 0;
  },
  async onPress(ctx) {
    const message = ctx.message;
    if (!message) {
      phoenix.ui.toast("message is not cached");
      return;
    }
    const { emojis, stickers } = expressions(message);
    const options: Option[] = [
      ...emojis.map((emoji) => ({
        label: `Copy emoji link: ${emoji.name}`,
        run: () =>
          phoenix.ui.copy(
            `https://cdn.discordapp.com/emojis/${emoji.id}.${emoji.animated ? "gif" : "webp"}?size=96`,
          ),
      })),
      ...stickers
        // format 3 is Lottie, which the CDN serves no raster for.
        .filter((sticker) => sticker.format !== 3)
        .map((sticker) => ({
          label: `Copy sticker link: ${sticker.name}`,
          run: () =>
            phoenix.ui.copy(
              `https://media.discordapp.net/stickers/${sticker.id}.${sticker.format === 4 ? "gif" : "png"}?size=160`,
            ),
        })),
      ...emojis.map((emoji) => ({
        label: `Delete emoji: ${emoji.name}`,
        run: () => remove(ctx, "emojis", emoji),
      })),
      ...stickers.map((sticker) => ({
        label: `Delete sticker: ${sticker.name}`,
        run: () => remove(ctx, "stickers", sticker),
      })),
    ];
    const truncated = options.length > MAX_OPTIONS;
    const shown = truncated ? options.slice(0, SHOWN_OPTIONS) : options;
    const picked = await phoenix.ui.choose({
      title: "Emoji actions",
      message: truncated
        ? `${options.length} actions; showing the first ${SHOWN_OPTIONS}. Shorten the message to see the rest.`
        : undefined,
      options: shown.map((option) => option.label),
    });
    if (picked >= 0 && picked < shown.length) await shown[picked].run?.();
  },
});
