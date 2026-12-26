import type { MediaTarget, VideoMediaTarget } from "@soundbot/shared";

import type { TabItem } from "../components/ui";

export function mediaTargetLabel(target?: string | null): string {
  switch ((target ?? "teamspeak").toLowerCase()) {
    case "discord":
      return "Discord";
    case "web":
    case "browser":
      return "Web";
    default:
      return "TeamSpeak";
  }
}

export function audioTargetTabs(prefix: string): TabItem<MediaTarget>[] {
  return [
    {
      value: "teamspeak",
      label: "TeamSpeak",
      id: `${prefix}-tab-teamspeak`,
      panelId: `${prefix}-panel-teamspeak`,
    },
    {
      value: "discord",
      label: "Discord",
      id: `${prefix}-tab-discord`,
      panelId: `${prefix}-panel-discord`,
    },
    {
      value: "web",
      label: "Web",
      id: `${prefix}-tab-web`,
      panelId: `${prefix}-panel-web`,
    },
  ];
}

export function videoTargetTabs(prefix: string): TabItem<VideoMediaTarget>[] {
  return [
    {
      value: "teamspeak",
      label: "TeamSpeak",
      id: `${prefix}-tab-teamspeak`,
      panelId: `${prefix}-panel-teamspeak`,
    },
    {
      value: "discord",
      label: "Discord",
      id: `${prefix}-tab-discord`,
      panelId: `${prefix}-panel-discord`,
    },
    {
      value: "web",
      label: "Web",
      id: `${prefix}-tab-web`,
      panelId: `${prefix}-panel-web`,
    },
  ];
}
