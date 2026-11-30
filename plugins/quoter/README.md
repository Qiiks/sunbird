# Quoter

Adds a **Quote** action to every message with text. The quote is a Markdown
blockquote with the author, the message time, mentions resolved to usernames
and custom emoji reduced to `:name:`; the page offers **Copy**.

## Host limitations

Equicord's Quoter draws a PNG/GIF card on a canvas and can upload it. Sunbird's
plugin runtime has no canvas, no binary `fetch` response, no file save and no
attachment upload, so the card and the send-as-image path are not available.
The quote text is the whole feature this port can carry.
