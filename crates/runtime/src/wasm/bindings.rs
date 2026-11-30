wasmtime::component::bindgen!({
   path: "../../wit",
   world: "plugin",
   exports: { default: async | store },
   with: {
      "sunbird:plugin/commands.command": crate::wasm::imports::Command,
      "sunbird:plugin/discord.interceptor": crate::wasm::imports::Interceptor,
      "sunbird:plugin/gateway.payload": crate::wasm::imports::Payload,
      "sunbird:plugin/gateway.subscription": crate::wasm::imports::Subscription,
      "sunbird:plugin/messages.send-hook": crate::wasm::imports::SendHook,
      "sunbird:plugin/tweaks.held": crate::wasm::imports::Held,
      "sunbird:plugin/ui.decorator": crate::wasm::imports::Decorator,
      "sunbird:plugin/ui.mounted": crate::wasm::imports::Mounted,
      "sunbird:plugin/ui.node": crate::wasm::imports::Node,
      "sunbird:plugin/ui.virtual-list": crate::wasm::imports::VirtualList,
   },
});
