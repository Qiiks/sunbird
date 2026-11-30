# Timezones

`/timezone Europe/London` sets your zone; `/timezone <user id> Europe/London`
sets someone else's from what they told you. Your zone shows next to your
messages, and on your profile on mobile. Other users show a zone only when you
stored one.

The table in `src/zones.ts` is generated from the system IANA data for
2024-2031, with aliases for the names people type that ICU spells differently
(`Asia/Kolkata` for `Asia/Calcutta`, `Europe/Kyiv` for `Europe/Kiev`, and so
on):

```sh
node plugins/timezones/scripts/build-zones.mjs
```

## Host limitations

QuickJS has no `Intl`, so the plugin formats from the bundled transitions
instead of a formatter. Desktop has no profile sections, so the profile line is
registered on mobile only; desktop shows the time in the message header. There
is no minute tick (`phoenix.sleep` exists but accessories redraw on their own
schedule), so a time can be up to a few minutes stale until the row is drawn
again. Equicord's optional `timezone.creations.works` database and its OAuth
flow are not ported: they would send user ids to a third party. Zones outside
the table's years report that instead of guessing an offset.
