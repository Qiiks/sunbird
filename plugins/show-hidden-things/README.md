# ShowHiddenThings

Shows **Invites paused** on a server's tooltip in the server list, whether or
not the account can manage the server.

## Host limitations

Equicord also drops the permission check on the member mod view and draws
timeout icons in chat. Sunbird has no mod view surface, so that part has no
port; timeout durations are already drawn by the bundled
`show-timeout-duration` plugin. The tooltip row is Desktop only because the
host exposes `addServerTooltip` there.
