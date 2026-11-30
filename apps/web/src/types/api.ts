export type Channel = { id: string; name: string; parentId?: string };
export type User = { id: number | string; name: string; uid?: string; channelId: string };
export type HistoryEntry = { id: number | string; title?: string; status: string; source: string };
