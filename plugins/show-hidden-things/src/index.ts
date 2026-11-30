// Equicord's ShowHiddenThings has three parts: timeout icons (Sunbird's
// show-timeout-duration plugin already draws them), the invites-paused server
// tooltip, and mod view in every server. Only the tooltip maps onto the host.

const settings = phoenix.settings.define({
  showInvitesPaused: {
    type: "switch",
    title: "Show invites paused",
    description: "A row on the server tooltip when the server has disabled invites",
    default: true,
  },
});

const features = new Map<string, string[]>();

async function loadFeatures() {
  const rows = await phoenix.stores
    .sql<{ g: string; f: string | null }>(
      "SELECT k AS g, json_extract(CAST(v AS TEXT), '$.properties.features') AS f FROM guilds",
    )
    .catch(() => []);
  for (const { g, f } of rows) {
    try {
      features.set(g.replace(/^0+/, ""), f ? (JSON.parse(f) as string[]) : []);
    } catch {}
  }
}

loadFeatures();

// Guild payloads carry no features, so the cache is the only source; it fills
// in as servers load, and a slow refresh picks up later joins.
let unloaded = false;
phoenix.onUnload(() => {
  unloaded = true;
});
(async () => {
  while (!unloaded) {
    await phoenix.sleep(300_000);
    if (!unloaded) await loadFeatures();
  }
})();

const tooltip = phoenix.ui.addServerTooltip?.({
  render({ guildId }) {
    if (!settings.showInvitesPaused) return undefined;
    return features.get(guildId)?.includes("INVITES_DISABLED") ? "Invites paused" : undefined;
  },
});
