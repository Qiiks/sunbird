export default {
   description: "Schedules messages to send later, with a queue you can cancel",
   version: "0.1.0",
   author: "Qiiks",
   // Channel names come from the cache, which the `gateway` permission opens.
   permissions: ["gateway", "discord", "messages"],
} satisfies Phoenix.Manifest;
