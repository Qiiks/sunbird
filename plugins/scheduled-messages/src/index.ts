interface Entry {
  id: string;
  channelId: string;
  content: string;
  dueAt: number;
  createdAt: number;
  localId: string;
}

const QUEUE_KEY = "queue";
const QUEUE_CAP = 100;
const MINUTE = 60_000;

const isEntry = (value: unknown): value is Entry => {
  if (!value || typeof value !== "object") return false;
  const entry = value as Partial<Entry>;
  return (
    typeof entry.id === "string" &&
    typeof entry.channelId === "string" &&
    typeof entry.content === "string" &&
    typeof entry.dueAt === "number" &&
    Number.isFinite(entry.dueAt) &&
    typeof entry.createdAt === "number" &&
    Number.isFinite(entry.createdAt)
  );
};

const stored = phoenix.storage.get<Entry[]>(QUEUE_KEY);
// local ids die with the client, so restored entries start without a phantom
const queue: Entry[] = Array.isArray(stored)
  ? stored.filter(isEntry).slice(-QUEUE_CAP).map((entry) => ({ ...entry, localId: "" }))
  : [];

let unloaded = false;
let armed = false;
let page: Phoenix.PageHandle | null = null;

const settings = phoenix.settings.define({
  checkIntervalSeconds: {
    type: "number",
    title: "Check interval",
    description: "Seconds between delivery checks",
    default: 15,
  },
  maxPerMinute: {
    type: "number",
    title: "Max sends per minute",
    description: "Further due messages wait for a later check",
    default: 5,
  },
  notifyOnSend: {
    type: "switch",
    title: "Notify on send",
    description: "Toast when a scheduled message is delivered",
    default: true,
  },
  notifyOnFail: {
    type: "switch",
    title: "Notify on failure",
    description: "Toast when a scheduled message cannot be delivered",
    default: true,
  },
  showPhantoms: {
    type: "switch",
    title: "Show queued placeholders",
    description: "Show a local message in the target channel while it waits",
    default: true,
    onChange(on) {
      if (on) {
        void restorePhantoms();
      } else {
        for (const entry of queue) detachPhantom(entry);
        save();
      }
    },
  },
});

function save() {
  phoenix.storage.set(QUEUE_KEY, queue);
}

const pad = (value: number) => (value < 10 ? `0${value}` : String(value));

function clock(at: number): string {
  const date = new Date(at);
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function stamp(at: number): string {
  const date = new Date(at);
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${clock(at)}`;
}

function attachPhantom(entry: Entry) {
  if (!settings.showPhantoms) return;
  entry.localId = phoenix.messages.addLocal(
    entry.channelId,
    `⏰ ${clock(entry.dueAt)} — ${entry.content}`,
    { author: "Scheduled" },
  );
}

function detachPhantom(entry: Entry) {
  if (!entry.localId) return;
  phoenix.messages.deleteLocal(entry.channelId, entry.localId);
  entry.localId = "";
}

function enqueue(channelId: string, content: string, dueAt: number): Entry {
  if (queue.length >= QUEUE_CAP) {
    const dropped = queue.shift();
    if (dropped) detachPhantom(dropped);
    phoenix.ui.toast("Scheduled queue is full, dropped the oldest message");
  }
  const entry: Entry = {
    id: Date.now().toString(36) + Math.random().toString(36).slice(2, 8),
    channelId,
    content,
    dueAt,
    createdAt: Date.now(),
    localId: "",
  };
  queue.push(entry);
  attachPhantom(entry);
  save();
  return entry;
}

function remove(id: string): boolean {
  const index = queue.findIndex((entry) => entry.id === id);
  if (index < 0) return false;
  const [entry] = queue.splice(index, 1);
  detachPhantom(entry);
  save();
  return true;
}

function cancelAll() {
  const count = queue.length;
  for (const entry of queue) detachPhantom(entry);
  queue.length = 0;
  save();
  if (count) phoenix.ui.toast(`Cancelled ${count} scheduled message${count === 1 ? "" : "s"}`);
}

const DELAYS: { label: string; at?(): number }[] = [
  { label: "Send now" },
  { label: "In 5 minutes", at: () => Date.now() + 5 * MINUTE },
  { label: "In 15 minutes", at: () => Date.now() + 15 * MINUTE },
  { label: "In 30 minutes", at: () => Date.now() + 30 * MINUTE },
  { label: "In 1 hour", at: () => Date.now() + 60 * MINUTE },
  { label: "In 3 hours", at: () => Date.now() + 3 * 60 * MINUTE },
  {
    label: "Tomorrow at 9:00",
    at() {
      const date = new Date();
      date.setDate(date.getDate() + 1);
      date.setHours(9, 0, 0, 0);
      return date.getTime();
    },
  },
];

// a dismissed picker returns -1, and the composer is already cleared, so the text goes out now
async function sendNow(channelId: string, content: string) {
  try {
    const response = await phoenix.discord.post(`/channels/${channelId}/messages`, { content });
    if (!response.ok) phoenix.ui.toast(`Send failed (${response.status})`);
  } catch {
    phoenix.ui.toast("Send failed");
  }
}

async function scheduleFromPicker(content: string, channelId: string) {
  const index = await phoenix.ui.choose({
    title: "Schedule message",
    options: DELAYS.map((delay) => delay.label),
  });
  const delay = index < 0 ? undefined : DELAYS[index];
  if (!delay?.at) {
    await sendNow(channelId, content);
    return;
  }
  const entry = enqueue(channelId, content, delay.at());
  phoenix.ui.toast(`Scheduled for ${stamp(entry.dueAt)}`);
}

function checkInterval(): number {
  const value = Math.round(settings.checkIntervalSeconds);
  return Number.isFinite(value) ? Math.min(3600, Math.max(1, value)) : 15;
}

function perMinute(): number {
  const value = Math.round(settings.maxPerMinute);
  return Number.isFinite(value) ? Math.max(1, value) : 5;
}

const recentSends: number[] = [];

function allowSend(): boolean {
  const cutoff = Date.now() - MINUTE;
  while (recentSends.length && recentSends[0] < cutoff) recentSends.shift();
  return recentSends.length < perMinute();
}

function retryAfterMs(response: Phoenix.FetchResponse): number {
  try {
    const seconds = response.json<{ retry_after?: number }>()?.retry_after;
    if (typeof seconds === "number" && Number.isFinite(seconds) && seconds > 0) {
      return Math.ceil(seconds * 1000);
    }
  } catch {
    // a body without JSON still means back off
  }
  return 1000;
}

async function drain() {
  const now = Date.now();
  const due = queue.filter((entry) => entry.dueAt <= now).sort((a, b) => a.dueAt - b.dueAt);
  for (const entry of due) {
    if (unloaded) return;
    if (!allowSend()) return;
    if (!queue.includes(entry)) continue;
    const response = await phoenix.discord.post(`/channels/${entry.channelId}/messages`, {
      content: entry.content,
    });
    if (unloaded) return;
    if (response.status === 429) {
      entry.dueAt = Date.now() + retryAfterMs(response);
      detachPhantom(entry);
      attachPhantom(entry);
      save();
      return;
    }
    if (!response.ok) {
      remove(entry.id);
      if (settings.notifyOnFail) phoenix.ui.toast(`Scheduled send failed (${response.status})`);
      continue;
    }
    recentSends.push(Date.now());
    remove(entry.id);
    if (settings.notifyOnSend) phoenix.ui.toast("Scheduled message sent");
  }
}

function queueText(): string {
  if (!queue.length) return "The queue is empty.";
  return queue
    .slice()
    .sort((a, b) => a.dueAt - b.dueAt)
    .map((entry) => {
      const name = channelNames.get(entry.channelId);
      return `${stamp(entry.dueAt)}  ${name ? `#${name}` : `channel ${entry.channelId}`}\n${entry.content}`;
    })
    .join("\n\n");
}

// Channel names come from Phoenix's cache, one query for every queued channel.
// A channel it has not seen yet keeps its id.
const channelNames = new Map<string, string>();

async function loadChannelNames() {
  const ids = [...new Set(queue.map((entry) => entry.channelId))].filter((id) => !channelNames.has(id));
  if (!ids.length) return;
  const padded = ids.map((id) => id.padStart(20, "0"));
  try {
    const rows = await phoenix.stores.sql<{ c: string; n: string | null }>(
      `SELECT substr(k, 22) AS c, json_extract(CAST(v AS TEXT), '$.name') AS n FROM channels` +
        ` WHERE substr(k, 22) IN (${padded.map(() => "?").join(",")})`,
      ...padded,
    );
    for (const row of rows) {
      if (typeof row.n === "string" && row.n) channelNames.set(row.c.replace(/^0+/, ""), row.n);
    }
  } catch {
    // the cache is optional; ids still identify the channel
  }
}

async function showQueue() {
  await loadChannelNames();
  const ordered = queue.slice().sort((a, b) => a.dueAt - b.dueAt);
  const sections: Phoenix.PageSection[] = [{ type: "code", title: "Queue", text: queueText() }];
  if (ordered.length) {
    // A long queue would be an unusable wall of buttons; the code section lists all of them.
    const buttons: Phoenix.PageButton[] = ordered.slice(0, 10).map((entry, index) => ({
      label: `Cancel ${index + 1}: ${clock(entry.dueAt)}`,
      danger: true,
      onPress: () => {
        remove(entry.id);
        void showQueue();
      },
    }));
    buttons.push({
      label: "Cancel all",
      danger: true,
      onPress: () => {
        cancelAll();
        void showQueue();
      },
    });
    sections.push({ type: "buttons", title: "Cancel", buttons });
  }
  page?.close();
  page = phoenix.ui.openPage({ title: "Scheduled messages", sections });
}

function parseDelay(input: string): number | null {
  const relative = /^(\d+)([mhd])$/.exec(input.toLowerCase());
  if (relative) {
    const amount = Number(relative[1]);
    if (!Number.isFinite(amount) || amount <= 0) return null;
    const unit = relative[2] === "m" ? MINUTE : relative[2] === "h" ? 60 * MINUTE : 24 * 60 * MINUTE;
    return Date.now() + amount * unit;
  }
  const match = /^(\d{1,2}):(\d{2})$/.exec(input);
  if (!match) return null;
  const hours = Number(match[1]);
  const minutes = Number(match[2]);
  if (hours > 23 || minutes > 59) return null;
  const date = new Date();
  date.setHours(hours, minutes, 0, 0);
  if (date.getTime() <= Date.now()) date.setDate(date.getDate() + 1);
  return date.getTime();
}

phoenix.commands.register({
  name: "schedule",
  description: "Schedule a message: /schedule <5m|2h|1d|HH:MM> <text>",
  execute: (args, ctx) => {
    const match = /^(\S+)\s+([\s\S]+)$/.exec(args.trim());
    if (!match) {
      ctx.reply("Usage: /schedule <5m|2h|1d|HH:MM> <text>");
      return;
    }
    const dueAt = parseDelay(match[1]);
    if (dueAt === null) {
      ctx.reply(`Unknown delay ${match[1]}. Use 5m, 2h, 1d or HH:MM.`);
      return;
    }
    const content = match[2].trim();
    if (!content) {
      ctx.reply("Message text is empty.");
      return;
    }
    if (!ctx.channelId) {
      ctx.reply("Open a channel first.");
      return;
    }
    const entry = enqueue(ctx.channelId, content, dueAt);
    ctx.reply(`Scheduled for ${stamp(entry.dueAt)}.`);
  },
});

phoenix.commands.register({
  name: "scheduled",
  description: "List and cancel scheduled messages",
  execute: () => {
    showQueue();
  },
});

// Desktop draws an inline SVG for a composer button and falls back to the
// label when the icon is a `res://` name, which only the mobile runtime reads.
const CLOCK_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">' +
  '<path d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20Zm0 18a8 8 0 1 1 0-16 8 8 0 0 1 0 16Z"/>' +
  '<path d="M12.6 6.8h-1.2v6.6l5.2 3.1.6-1-4.6-2.7V6.8Z"/></svg>';

phoenix.ui.addComposerButton({
  icon:
    phoenix.platform === "android" || phoenix.platform === "ios"
      ? "res://ic_mana_paper_clock"
      : CLOCK_ICON,
  label: "Schedule",
  onPress: () => {
    armed = !armed;
    phoenix.ui.toast(armed ? "The next message will be scheduled" : "Scheduling off");
  },
});

phoenix.messages.onSend((text, ctx) => {
  if (!armed) return;
  armed = false;
  if (!text.trim()) {
    phoenix.ui.toast("Nothing to schedule");
    return false;
  }
  if (!ctx.channelId) {
    phoenix.ui.toast("Open a channel first");
    return false;
  }
  void scheduleFromPicker(text, ctx.channelId);
  return false;
});

phoenix.onUnload(() => {
  unloaded = true;
  for (const entry of queue) detachPhantom(entry);
  save();
});

const channelSeen = new Map<string, boolean>();
let restoring = false;

async function visible(channelId: string): Promise<boolean> {
  const known = channelSeen.get(channelId);
  if (known !== undefined) return known;
  try {
    const response = await phoenix.discord.get(`/channels/${channelId}`);
    // only a definite answer is worth caching, a 429 or 5xx retries next tick
    if (response.ok || response.status === 403 || response.status === 404) {
      channelSeen.set(channelId, response.ok);
    }
    return response.ok;
  } catch {
    return false; // no session request yet, check again next tick
  }
}

async function restorePhantoms() {
  if (restoring || unloaded || !settings.showPhantoms) return;
  restoring = true;
  let attached = false;
  for (const entry of queue) {
    if (unloaded || !settings.showPhantoms) break;
    if (entry.localId) continue;
    if (await visible(entry.channelId)) {
      attachPhantom(entry);
      attached = true;
    }
  }
  restoring = false;
  if (attached) save();
}

void restorePhantoms();

void (async () => {
  for (;;) {
    await phoenix.sleep(checkInterval() * 1000);
    if (unloaded) return;
    await restorePhantoms();
    try {
      await drain();
    } catch (error) {
      // a request that never reached Discord stays queued for the next tick
      phoenix.log.warn("scheduled send failed", error);
    }
  }
})();
