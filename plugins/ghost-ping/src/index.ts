const { gateway } = phoenix;

const settings = phoenix.settings.define({
  notify: {
    type: "switch",
    title: "Notify",
    description: "Show a notification for a deleted message that pinged you",
    default: true,
  },
  ignoreBots: {
    type: "switch",
    title: "Ignore bots",
    description: "Skip messages from bots",
    default: true,
  },
  ignoreSelf: {
    type: "switch",
    title: "Ignore yourself",
    description: "Skip your own messages",
    default: true,
  },
  ignoreChannels: {
    type: "text",
    title: "Ignored channels",
    description: "Channel ids, separated by commas or spaces",
    default: "",
  },
  ignoreGuilds: {
    type: "text",
    title: "Ignored servers",
    description: "Server ids, separated by commas or spaces",
    default: "",
  },
  maxCached: {
    type: "number",
    title: "Cached messages",
    description: "How many recent messages to remember",
    default: 2000,
  },
});

interface Cached {
  id: string;
  channelId: string;
  guildId?: string;
  authorName: string;
  content: string;
  mentionIds: string[];
  mentionEveryone: boolean;
  at: number;
}

const TEN_MINUTES = 600_000;
const MAX_CHANNEL_NAMES = 10_000;
const messages = new Map<string, Cached>();
// Guild payloads carry channel names; nothing else in the API does.
const channelNames = new Map<string, string>();

let userId: string | undefined;

const ignoredIds = (list: string) => list.split(/[\s,]+/).filter(Boolean);

// Oldest first, so expiry stops at the first entry inside the window.
const prune = (now: number) => {
  for (const [id, message] of messages) {
    if (now - message.at < TEN_MINUTES) break;
    messages.delete(id);
  }
  const cap = Number.isFinite(settings.maxCached) ? Math.max(0, Math.floor(settings.maxCached)) : 2000;
  while (messages.size > cap) {
    const oldest = messages.keys().next().value;
    if (oldest === undefined) break;
    messages.delete(oldest);
  }
};

phoenix.on(gateway.messageCreate, (message) => {
  if (
    (settings.ignoreBots && message.author.bot === true) ||
    (settings.ignoreSelf && message.author.id === userId) ||
    ignoredIds(settings.ignoreChannels).includes(message.channel_id) ||
    (message.guild_id !== undefined && ignoredIds(settings.ignoreGuilds).includes(message.guild_id))
  )
    return;
  const now = Date.now();
  prune(now);
  messages.set(message.id, {
    id: message.id,
    channelId: message.channel_id,
    guildId: message.guild_id,
    authorName: message.author.global_name ?? message.author.username,
    content: message.content,
    mentionIds: message.mentions.map((mention) => mention.id),
    mentionEveryone: message.mention_everyone,
    at: now,
  });
});

const alert = (message: Cached) => {
  if (!settings.notify) return;
  const name = channelNames.get(message.channelId);
  const body =
    `${message.authorName} deleted a message that pinged you in ${name ? `#${name}` : `channel ${message.channelId}`}` +
    (message.content ? `: ${message.content.slice(0, 100)}` : "");
  phoenix.ui.notify({ title: "Ghost ping", body });
};

const deleted = (id: string) => {
  const message = messages.get(id);
  if (!message) return;
  messages.delete(id);
  if (message.mentionEveryone || (userId !== undefined && message.mentionIds.includes(userId)))
    alert(message);
};

// Observation only: returning false from a before hook drops the delete for
// the client and every other plugin.
phoenix.hook(gateway.messageDelete, {
  before(payload) {
    deleted(payload.id);
  },
});

phoenix.hook(gateway.messageDeleteBulk, {
  before(payload) {
    for (const id of payload.ids) deleted(id);
  },
});

// READY skips the event registry on mobile, so this only fires on Desktop.
if (gateway.ready) phoenix.on(gateway.ready, (ready) => (userId = ready.user?.id ?? userId));
if (gateway.guildCreate)
  phoenix.on(gateway.guildCreate, (guild) => {
    for (const channel of guild.channels ?? []) {
      if (channel.name) channelNames.set(channel.id, channel.name);
    }
    while (channelNames.size > MAX_CHANNEL_NAMES) {
      const oldest = channelNames.keys().next().value;
      if (oldest === undefined) break;
      channelNames.delete(oldest);
    }
  });

phoenix.discord
  .me()
  .then((me) => {
    if (me?.id && userId === undefined) userId = me.id;
  })
  .catch(() => {});

// Honest limits: role mentions are not detected (no reliable self-role lookup),
// muted channels are not known, and only messages this client saw while running
// are cached.
