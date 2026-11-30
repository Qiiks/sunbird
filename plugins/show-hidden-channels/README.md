# ShowHiddenChannels

`/hidden` lists every channel in the open server that this account cannot view,
computed from the cached guild, member, role, and channel overwrites with the
same permission engine as `permissions-viewer`. Picking one shows the fields
Discord still sends for it: type, parent, position, slowmode, bitrate, RTC
region, video quality, archive duration, forum layout, sort order, and topic
when present.

Message fetches for a channel on that list are dropped before they reach
Discord.

## Host limitations

Equicord draws these channels as rows in the channel list with a lock and
replaces their name with the real one. Phoenix owns the channel list and sends
no message content for a channel the account cannot view, so:

- no channel-list rows, no unread suppression, and no voice occupancy
- names, topics, and members appear only when Discord sent them to this
  account, which it usually does not
- the list covers the server of the channel you are in, not the whole guild
  list UI
