import { Channel, invoke } from "@tauri-apps/api/core";

export type AppUpdateEvent =
  | { event: "Started"; data: { contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Installing" };

export function installAppUpdate(rid: number, onEvent: (event: AppUpdateEvent) => void): Promise<void> {
  const channel = new Channel<AppUpdateEvent>();
  channel.onmessage = onEvent;
  return invoke("install_app_update", { rid, onEvent: channel });
}
