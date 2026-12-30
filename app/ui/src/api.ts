// Typed bridge to the Rust backend. Every command the UI calls is listed in
// `Commands`, with the argument and result types the Rust side uses
// (app/src-tauri/src/commands.rs), so a mismatch is a compile error.
//
// In a normal browser there is no Tauri; mock.ts installs a stand-in
// backend on window.__TAURI__ before anything here runs.
import "./mock";
import type { Category } from "./util";

export type Status = "queued" | "downloading" | "paused" | "completed" | "error";
export type Header = [string, string];

/** A download window's "When done" tab. `unpack: null` follows Settings. */
export interface WhenDone { quiet: boolean; openFile: boolean; openFolder: boolean; unpack: boolean | null; then: string }
export interface Item {
  limitKib?: number;
  whenDone?: WhenDone;
  id: number;
  url: string;
  filename: string;
  path: string;
  size: number | null;
  downloaded: number;
  status: Status;
  error: string | null;
  category: string;
  queue: string;
  addedAt: number;
  completedAt: number | null;
  resumable: boolean;
  headers: Header[];
  remaining: [number, number][];
  /** Live (start, pos, end) per connection. */
  segments: [number, number, number][];
  speed: number;
  connections: number;
  format: string | null;
  torrentFiles: number[] | null;
  torrentPrio?: number[];
  subtitles?: string | null;
  note: string | null;
  checksum?: string | null;
  verified?: boolean;
  peers?: number | null;
  seeds?: number | null;
}

export interface Settings {
  downloadDir: string;
  connections: number;
  maxConcurrent: number;
  queues: Record<string, number>;
  speedLimitKib: number;
  sortIntoCategories: boolean;
  /** Each category's folder and extensions (Settings, #30). */
  categories: Category[];
  askBeforeDownload: boolean;
  notifyOnComplete: boolean;
  offerExtension: boolean;
  onboardingDismissed: boolean;
  welcomeDone: boolean;
  showProgressWindow: boolean;
  closeToTray: boolean;
  /** "terminal", "default", "panel" or a classic theme's name. */
  look: string;
  theme: "system" | "light" | "dark" | string;
  material: "acrylic" | "mica" | "micaalt" | "solid" | string;
  seedUntil: "stop" | "1" | "2" | "forever" | string;
  startWithSystem: boolean;
  /** Open magnet links and .torrent files with SwiftDL. */
  torrentLinks: boolean;
  /** File types the browser keeps for itself. */
  ignoredTypes: string[];
  autoUpdateCheck: boolean;
  includeDevBuilds: boolean;
  debugLog: boolean;
  /** Once all downloads finish: "nothing", "close", "sleep" or "shutdown". */
  whenDone: string;
  /** The queue is held until this time (ms since epoch); 0 = no schedule. */
  startAt: number;
  dailyStart: string;
  dailyEnd: string;
  /** Proxy for downloads, like http://127.0.0.1:8080; empty follows the system's. */
  proxy: string;
  /** Send downloads out from this local address only (a VPN adapter's). */
  bindAddress: string;
  /** Offer to download a link on the clipboard when switching to SwiftDL. */
  watchClipboard: boolean;
  /** Unpack finished archives beside themselves. */
  extractArchives: boolean;
  /** "realdebrid", "alldebrid" or "premiumize". */
  debridProvider: string;
  /** The service's API token; empty = not used. */
  debridToken: string;
  /** Interface size in percent (90-150). */
  uiScale: number;
  /** "ask", "high" (best up to 1080p), "best" or "audio". */
  videoDefault: string;
  /** Subtitle languages to embed, like "en, hi"; empty = none. */
  videoSubtitles: string;
  /** SponsorBlock: "off", "mark" or "remove". */
  videoSponsorblock: string;
  /** Embed the title, channel, chapters and thumbnail. */
  videoEmbedInfo: boolean;
  /** A local aria2-compatible API; applies after a restart. */
  apiEnabled: boolean;
  apiPort: number;
  apiSecret: string;
  /** Let other devices on the network reach the API and the web remote. */
  apiLan: boolean;
  /** Look for a newer release on a schedule. */
  /** Hours between automatic update checks (1, 6, 12 or 24). */
  updateIntervalHours: number;
  /** The release the user skipped; empty = none. */
  skippedUpdateVersion: string;
  siteLimits?: Record<string, number>;
  /** How the list is ordered: "date", "name" or "size". */
  listSortBy: "date" | "name" | "size";
  /** "compact", "normal" or "comfortable". */
  rowHeight: string;
}

export interface Incoming {
  url: string;
  filename?: string | null;
  referrer?: string | null;
  cookies?: string | null;
  userAgent?: string | null;
  /** "POST" when the page started the download with a form POST. */
  method?: string | null;
  body?: string | null;
  contentType?: string | null;
  /** A video's qualities, read from the page by the extension. */
  qualities?: Quality[] | null;
  pick?: number | null;
}

export interface AppState { items: Item[]; settings: Settings; pending: Incoming[]; version: string }
export interface UpdateInfo { tag: string; url: string; prerelease: boolean; asset: string | null; size: number; canInstall: boolean }
export interface ToolsStatus { dir: string; ytdlp: boolean; deno: boolean; ffmpeg: boolean; ffmpegDownloadable: boolean; portable: boolean }
export interface ToolUpdate { name: string; current: string; latest: string }
/** Phone pairing: "ready" with a link and QR code, or why not. */
export interface PhoneLink { state: "ready" | "restart" | "offline" | "off"; url: string | null; qr: string | null }
/** The AI assistant (MCP) connection, and the program assistants start. */
export interface AiSetup { state: "ready" | "restart" | "off"; exe: string }
export interface ProbeInfo { filename: string; size: number | null; resumable: boolean; category: string; dir: string }
export interface BrowserStatus { id: string; name: string; installed: boolean; autoOffer: boolean; lastSeen?: number | null }
export interface IntegrationStatus { browsers: BrowserStatus[]; lastSeen: number | null; storeUrl: string; storeAvailable: boolean }
export interface Quality { label: string; format: string; ext: string; size: number | null }
export interface Stream {
  id: string; kind: "video" | "audio" | "both"; ext: string; videoCodec: string | null; audioCodec: string | null;
  width: number | null; height: number | null; fps: number | null; bitrate: number | null; sampleRate: number | null;
  size: number | null; note: string;
}
export interface Subtitle { code: string; name: string; auto: boolean }
export interface MediaInfo { title: string; site: string; duration: number | null; qualities: Quality[]; streams: Stream[]; subtitles: Subtitle[] }
export interface PlaylistInfo { title: string; entries: { url: string; title: string; duration: number | null }[] }

export interface TorrentInfo { name: string; size: number; files: { path: string; size: number }[] }
export interface AddRequest {
  url: string; filename: string; dir: string; headers?: Header[]; start: boolean;
  window?: string | null; format?: string | null; size?: number | null; torrentFiles?: number[] | null;
  torrentPrio?: number[]; subtitles?: string | null;
  checksum?: string | null;
  mirrors?: string[];
}

type Ids = { ids: number[] };
type Browser = { browser: string };
/** What the automatic update checks found. */
export interface Updates { checked: boolean; app: UpdateInfo | null; includeDev: boolean; tools: ToolUpdate[] }

export interface Commands {
  get_state: [void, AppState];
  duplicate_note: [{ url: string }, string | null];
  probe_url: [{ url: string; headers: Header[]; filename?: string | null }, ProbeInfo];
  probe_media: [{ url: string; headers: Header[] }, MediaInfo];
  probe_note: [void, string | null];
  add_links: [{ text: string }, number];
  is_playlist_url: [{ url: string }, boolean];
  probe_playlist: [{ url: string }, PlaylistInfo];
  add_playlist: [{ entries: { url: string; title: string }[]; mode: string }, number];
  set_url: [{ id: number; url: string }, void];
  download_next: [{ id: number }, boolean];
  set_queue: [{ id: number; queue: string }, void];
  set_options: [{ id: number; limitKib: number; whenDone: WhenDone; remember: boolean }, void];
  add_metalink: [{ url: string }, [string, number]];
  grab_page: [{ url: string }, { url: string; name: string }[]];
  open_in_browser: [{ url: string }, void];
  is_media_url: [{ url: string }, boolean];
  is_torrent_url: [{ url: string; filename: string | null }, boolean];
  probe_torrent: [{ url: string; headers: Header[] }, TorrentInfo];
  open_new_download: [{ url: string }, void];
  default_dir: [{ filename: string }, string];
  add_download: [{ req: AddRequest }, number];
  pause: [Ids, void];
  resume: [Ids, void];
  restart: [Ids, void];
  remove: [Ids & { deleteFiles: boolean }, void];
  open_file: [{ id: number }, void];
  open_folder: [{ id: number }, void];
  set_settings: [{ settings: Settings }, void];
  /** Cancels the countdown to sleep or shutdown. */
  cancel_power: [void, void];
  set_zoom: [{ percent: number }, void];
  phone_link: [void, PhoneLink];
  connect_phone: [void, PhoneLink];
  restart_app: [void, void];
  ai_setup: [{ enable: boolean }, AiSetup];
  open_url: [{ url: string }, void];
  extension_dir: [void, string | null];
  open_extension_folder: [void, void];
  open_extensions_page: [Browser, void];
  open_log: [void, void];
  pick_folder: [{ start: string | null }, string | null];
  integration_status: [void, IntegrationStatus];
  open_store: [Browser, void];
  get_item: [{ id: number }, Item | null];
  confirm_info: [{ token: number }, Incoming | null];
  forget_confirm: [{ token: number }, void];
  show_main: [void, void];
  /** Opens the main window at one download. */
  show_item: [{ id: number }, void];
  take_reveal: [void, number | null];
  get_updates: [void, Updates];
  /** Makes a download's card window as tall as the card needs. */
  fit_window: [{ height: number }, void];
  minimize_to_tray: [void, void];
  check_update: [{ includeDev: boolean }, UpdateInfo | null];
  tools_status: [void, ToolsStatus];
  install_tools: [void, void];
  update_tools: [void, void];
  check_tools_update: [void, ToolUpdate[]];
  tools_note: [void, string | null];
  open_log_folder: [void, void];
  app_info: [void, { tag: string; repo: string; logFile: string }];
  set_skipped_update_version: [{ version: string }, void];
  install_update: [{ tag: string; includeDev: boolean }, void];
  check_files_exists: [{ ids: number[] }, number[]];
}
export interface Events {
  downloads: Item[];
  settings: Settings;
  incoming: unknown;
  reveal: number;
  updates: Updates;
  /** The countdown to sleep or shutdown, every second; null when it is over. */
  power: { action: "sleep" | "shutdown"; left: number } | null;
  "update-progress": { phase: "downloading" | "verifying" | "starting"; downloaded: number; total: number | null };
}

// ---------- the Tauri globals (withGlobalTauri) ----------
interface TauriWindow {
  label: string;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  close(): Promise<void>;
  hide(): Promise<void>;
  show(): Promise<void>;
  setFocus(): Promise<void>;
  setTitle(t: string): Promise<void>;
  setSize(s: unknown): Promise<void>;
  isMaximized(): Promise<boolean>;
  onResized(cb: () => void): Promise<() => void>;
  onDragDropEvent?(cb: (e: { payload: { type: string; paths?: string[] } }) => void): Promise<() => void>;
}
interface TauriGlobal {
  core: { invoke(cmd: string, args?: unknown): Promise<unknown> };
  event: { listen(ev: string, cb: (e: { payload: unknown }) => void): Promise<() => void> };
  window?: { getCurrentWindow?(): TauriWindow };
  dpi?: { LogicalSize: new (w: number, h: number) => unknown };
}
declare global {
  interface Window {
    __TAURI__: TauriGlobal;
    setTheme(next: { look: string; theme: string; material: string }): void;
    /** Loads the main window's page for a saved theme, if it isn't showing it. */
    showLayout(look: string): void;
  }
}

type Args<K extends keyof Commands> = Commands[K][0];
export function invoke<K extends keyof Commands>(
  cmd: K,
  ...args: Args<K> extends void ? [] : [Args<K>]
): Promise<Commands[K][1]> {
  return window.__TAURI__.core.invoke(cmd, args[0]) as Promise<Commands[K][1]>;
}

export function listen<K extends keyof Events>(ev: K, cb: (e: { payload: Events[K] }) => void): Promise<() => void> {
  return window.__TAURI__.event.listen(ev, cb as (e: { payload: unknown }) => void);
}

export const currentWindow = (): TauriWindow | undefined => window.__TAURI__.window?.getCurrentWindow?.();
export const LogicalSize = window.__TAURI__.dpi?.LogicalSize;

/** The page's elements by id. Every id passed is in the page's HTML, so the
 *  result is never null; the type covers the element kinds the pages use. */
export type El = HTMLElement & HTMLInputElement & HTMLDialogElement & HTMLCanvasElement & HTMLSelectElement & HTMLFormElement;
export const $ = (id: string): El => document.getElementById(id) as El;
