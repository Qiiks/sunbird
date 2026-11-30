export default {
   description: "Copies emoji and sticker links from messages, and deletes expressions from your servers",
   version: "0.1.0",
   author: "Qiiks",
   // stores, which holds the channel-to-guild cache, comes with gateway.
   permissions: ["gateway", "discord"],
} satisfies Phoenix.Manifest;
