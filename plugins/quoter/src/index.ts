// Equicord's Quoter renders a PNG card on a canvas. QuickJS has no canvas,
// binary fetch or attachment upload, so this port produces the quote itself as
// a Markdown blockquote; the image card is a named host limitation.

const usernames = new Map<string, string>();

async function username(id: string) {
  const known = usernames.get(id);
  if (known) return known;
  const rows = await phoenix.stores
    .sql<{ username: string | null; global_name: string | null }>(
      "SELECT json_extract(CAST(v AS TEXT), '$.username') AS username," +
        " json_extract(CAST(v AS TEXT), '$.global_name') AS global_name" +
        " FROM users WHERE k = ? LIMIT 1",
      id.padStart(20, "0"),
    )
    .catch(() => []);
  const name = rows[0]?.global_name || rows[0]?.username;
  if (!name) return undefined;
  usernames.set(id, name);
  if (usernames.size > 20_000) usernames.delete(usernames.keys().next().value!);
  return name;
}

// Mentions and custom emoji render as their readable names; a user missing
// from the cache keeps the id instead of an empty name.
async function readable(text: string) {
  const ids = [...new Set([...text.matchAll(/<@!?(\d+)>/g)].map((match) => match[1]))];
  const names = new Map(
    await Promise.all(
      ids.map(async (id) => [id, (await username(id)) ?? id] as const),
    ),
  );
  return text
    .replace(/<@!?(\d+)>/g, (_, id: string) => `@${names.get(id)}`)
    .replace(/<(a?):(\w+):\d+>/g, (_, _animated, name: string) => `:${name}:`);
}

async function quoteOf(message: Phoenix.Message) {
  const body = await readable(message.content.trim());
  const author =
    message.author?.global_name ||
    message.author?.username ||
    (message.author?.id ? await username(message.author.id) : undefined) ||
    "unknown";
  const when = new Date(message.timestamp ?? Date.now()).toISOString().slice(0, 16).replace("T", " ");
  const lines = body.split("\n").map((line) => `> ${line}`).join("\n");
  return `> **${author}** · ${when}\n>\n${lines}`;
}

phoenix.ui.addMessageAction({
  label: "Quote",
  icon: "res://ic_mana_angle_brackets",
  visible: (ctx) => !!ctx.message?.content?.trim(),
  async onPress(ctx) {
    const message = ctx.message;
    if (!message?.content?.trim()) {
      phoenix.ui.toast("This message has no text to quote");
      return;
    }
    const quote = await quoteOf(message);
    phoenix.ui.openPage({
      title: "Quote",
      sections: [
        {
          type: "text",
          text: "Image cards need a host rasterizer, so this quote is text: copy it, or paste it into the message box.",
        },
        { type: "code", text: quote, monospace: true },
        {
          type: "buttons",
          buttons: [
            {
              label: "Copy",
              onPress: () => {
                phoenix.ui.copy(quote);
                phoenix.ui.toast("Quote copied");
              },
            },
          ],
        },
      ],
    });
  },
});
