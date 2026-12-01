// HTTP API for rooms and guest sessions.

import type { ClientContent, Phase } from "./content.ts";

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
  ) {
    super(code);
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, {
      method,
      credentials: "same-origin",
      cache: "no-store",
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError(0, "NETWORK_ERROR");
  }
  if (response.status === 204) return undefined as T;
  const data = (await response.json().catch(() => ({}))) as { code?: string };
  if (!response.ok) throw new ApiError(response.status, data.code ?? "UNKNOWN_ERROR");
  return data as T;
}

export interface Joined {
  roomCode: string;
  playerId: number;
}

export interface SessionInfo extends Joined {
  phase: Phase;
}

export const api = {
  content: () => request<ClientContent>("GET", "/api/v1/content"),
  createRoom: (displayName: string) => request<Joined>("POST", "/api/v1/rooms", { displayName }),
  joinRoom: (roomCode: string, displayName: string) =>
    request<Joined>("POST", `/api/v1/rooms/${encodeURIComponent(roomCode)}/join`, { displayName }),
  session: () => request<SessionInfo>("GET", "/api/v1/session"),
  leave: () => request<void>("POST", "/api/v1/session/leave"),
};

const MESSAGES: Record<string, string> = {
  NETWORK_ERROR: "サーバーに接続できませんでした。",
  INVALID_NAME: "表示名は前後の空白を除いて1〜16文字にしてください。",
  INVALID_CODE: "部屋コードは8桁の英数字です。",
  ROOM_NOT_FOUND: "部屋が見つかりません。コードを確認してください。",
  ROOM_FULL: "部屋が満員です。",
  ROOM_IN_PROGRESS: "この部屋はすでに挑戦を始めています。",
  ALREADY_IN_ROOM: "すでに別の部屋に参加しています。先に部屋を出てください。",
  RATE_LIMITED: "操作が多すぎます。しばらく待ってからお試しください。",
  BAD_ORIGIN: "このページからは操作できません。",
  ROOM_GONE: "参加していた部屋はもう存在しません。",
  NO_SESSION: "参加中の部屋はありません。",
  CHARACTER_TAKEN: "そのキャラクターはすでに選ばれています。",
  CHARACTER_NOT_SELECTED: "先にキャラクターを選んでください。",
  NOT_HOST: "ホストだけが操作できます。",
  CANNOT_START: "開始条件を満たしていません。",
  VERSION_MISMATCH: "ゲームが更新されました。ページを再読み込みしてください。",
  WAITING_FOR_PLAYERS: "参加者があと1人必要です。",
  NO_STAGES_FOR_TEAM: "この組み合わせで遊べるステージがありません。別のキャラクターを選んでください。",
  NOT_READY: "全員の準備完了を待っています。",
  PLAYER_DISCONNECTED: "接続していない参加者がいます。",
  NOT_IN_LOBBY: "ロビーでのみ操作できます。",
  OK: "購入しました。",
  OUT_OF_RANGE: "ショップの近くで購入してください。",
  SOLD_OUT: "在庫切れです。",
  SLOT_FULL: "所持枠がいっぱいです（1人1枠）。",
  INSUFFICIENT_COINS: "共有コインが足りません。",
  FALLEN: "落下中は購入できません。",
  STAGE_MISMATCH: "ステージが変わったため購入できませんでした。",
  REQUEST_CONFLICT: "購入リクエストが重複しました。",
};

export function describe(code: string): string {
  return MESSAGES[code] ?? `エラーが発生しました（${code}）。`;
}
