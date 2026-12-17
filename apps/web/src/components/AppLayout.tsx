import {
  Activity,
  AudioLines,
  Command,
  HeartPulse,
  History,
  LogOut,
  Menu,
  Mic2,
  Play,
  Plug,
  Settings,
  Users,
  Video,
} from "lucide-react";
import { useEffect, useState } from "react";
import { NavLink, Route, Routes } from "react-router-dom";

import { usePlaybackEvents } from "../hooks/usePlaybackEvents";
import { api, DEBUG } from "../lib/api";
import { cx } from "../lib/class-names";
import { Commands } from "../pages/commands";
import { Dashboard } from "../pages/dashboard";
import { Diagnostics } from "../pages/diagnostics";
import { History as HistoryList } from "../pages/history";
import { Music } from "../pages/music";
import { Settings as SettingsView } from "../pages/settings";
import { Sounds } from "../pages/sounds";
import { TeamSpeak } from "../pages/teamspeak";
import { Videos } from "../pages/videos";
import { VoiceTriggers } from "../pages/voice-triggers";
import { FloatingDebugControls } from "./nowPlaying/FloatingDebugControls";
import { FloatingMediaPlayer } from "./nowPlaying/FloatingMediaPlayer";
import { FloatingPlayerHeaderTrigger } from "./nowPlaying/FloatingPlayerHeaderTrigger";
import { Button } from "./ui";

const SIDEBAR_STORAGE_KEY = "soundbot:sidebar:open";

const navItems = [
  ["/", "Dashboard", Activity],
  ["/sounds", "Soundboard", AudioLines],
  ["/music", "Music Player", Play],
  ["/videos", "Vídeos", Video],
  ["/commands", "Comandos", Command],
  ["/voice-triggers", "Voice Triggers", Mic2],
  ["/teamspeak", "TeamSpeak", Users],
  ["/history", "Histórico", History],
  ["/diagnostics", "Diagnóstico", HeartPulse],
  ["/settings", "Configurações", Settings],
] as const;

const linkBase =
  "flex shrink-0 items-center gap-3 rounded-lg px-3 py-2.5 text-slate-400 transition-colors hover:bg-[#1f2c46] hover:text-slate-50";

function readSidebarPreference(): boolean {
  try {
    return localStorage.getItem(SIDEBAR_STORAGE_KEY) !== "false";
  } catch {
    return true;
  }
}

export function AppLayout() {
  usePlaybackEvents();

  const [sidebarOpen, setSidebarOpen] = useState(readSidebarPreference);

  useEffect(() => {
    try {
      localStorage.setItem(SIDEBAR_STORAGE_KEY, String(sidebarOpen));
    } catch {
      // Storage may be unavailable in restricted environments.
    }
  }, [sidebarOpen]);

  useEffect(() => {
    if (!sidebarOpen) return;

    const mediaQuery = window.matchMedia("(width < 768px)");
    const root = document.documentElement;
    const body = document.body;

    const previous = {
      rootOverflow: root.style.overflow,
      rootOverscroll: root.style.overscrollBehavior,
      bodyOverflow: body.style.overflow,
      bodyPosition: body.style.position,
      bodyTop: body.style.top,
      bodyWidth: body.style.width,
    };

    let locked = false;
    let scrollY = 0;

    function lockScroll() {
      if (locked) return;

      scrollY = window.scrollY;

      root.style.overflow = "hidden";
      root.style.overscrollBehavior = "none";

      body.style.overflow = "hidden";
      body.style.position = "fixed";
      body.style.top = `-${scrollY}px`;
      body.style.width = "100%";

      locked = true;
    }

    function unlockScroll() {
      if (!locked) return;

      root.style.overflow = previous.rootOverflow;
      root.style.overscrollBehavior = previous.rootOverscroll;

      body.style.overflow = previous.bodyOverflow;
      body.style.position = previous.bodyPosition;
      body.style.top = previous.bodyTop;
      body.style.width = previous.bodyWidth;

      window.scrollTo({
        top: scrollY,
        behavior: "instant",
      });

      locked = false;
    }

    function updateScrollLock() {
      if (mediaQuery.matches) {
        lockScroll();
      } else {
        unlockScroll();
      }
    }

    updateScrollLock();

    mediaQuery.addEventListener("change", updateScrollLock);

    return () => {
      mediaQuery.removeEventListener("change", updateScrollLock);
      unlockScroll();
    };
  }, [sidebarOpen]);

  useEffect(() => {
    if (!sidebarOpen) return;

    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape" && !event.defaultPrevented) {
        setSidebarOpen(false);
      }
    }

    window.addEventListener("keydown", handleKeyDown);

    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [sidebarOpen]);

  return (
    <div className="min-h-dvh md:flex">
      {sidebarOpen && (
        <button
          type="button"
          tabIndex={-1}
          aria-label="Fechar menu lateral"
          className={cx(
            "fixed inset-0 z-40",
            "bg-black/60 backdrop-blur-sm",
            "touch-none overscroll-none",
            "md:hidden",
          )}
          onClick={() => setSidebarOpen(false)}
        />
      )}

      <aside
        id="app-sidebar"
        hidden={!sidebarOpen}
        className={cx(
          "fixed top-0 bottom-0 left-0 z-50",
          "w-72 max-w-[85vw]",
          "flex-col overflow-hidden",
          "border-r border-[#293244]",
          "bg-[#101725] shadow-2xl",
          "md:sticky md:top-0 md:bottom-auto md:z-auto",
          "md:h-dvh md:w-60 md:max-w-none md:shrink-0",
          "md:shadow-none",
          sidebarOpen ? "flex" : "hidden",
        )}
      >
        <div className="flex shrink-0 items-center gap-3 px-5 py-5 md:py-6">
          <img
            src="/assets/logo/logo-colorida.png.png"
            alt=""
            width={138}
            height={118}
            className="h-10 w-auto shrink-0"
          />

          <strong className="flex-1 text-lg">SoundBot</strong>

          <Button
            type="button"
            variant="subtle"
            icon
            className="size-8 border-transparent"
            aria-label="Fechar menu lateral"
            aria-controls="app-sidebar"
            aria-expanded={sidebarOpen}
            onClick={() => setSidebarOpen(false)}
          >
            <Menu size={21} />
          </Button>
        </div>

        <nav
          aria-label="Navegação principal"
          className={cx(
            "min-h-0 flex-1",
            "flex flex-col gap-1",
            "overflow-x-hidden overflow-y-auto",
            "overscroll-contain touch-pan-y",
            "px-4 pb-4",
            "[scrollbar-width:thin]",
            "[scrollbar-color:#5276ac_#1e293b]",
            "[scrollbar-gutter:stable]",
          )}
        >
          {navItems.map(([path, label, Icon]) => (
            <NavLink
              key={path}
              to={path}
              end={path === "/"}
              onClick={() => {
                if (window.matchMedia("(width < 768px)").matches) {
                  setSidebarOpen(false);
                }
              }}
              className={({ isActive }) => cx(linkBase, isActive && "bg-[#1f2c46] text-slate-50")}
            >
              <Icon size={18} className="shrink-0" />

              <span className="truncate">{label}</span>
            </NavLink>
          ))}
        </nav>

        <div className="shrink-0 border-t border-[#293244] p-4">
          <Button
            type="button"
            variant="subtle"
            className="w-full justify-start border-transparent"
            onClick={async () => {
              await api("/auth/logout", "POST");
              location.reload();
            }}
          >
            <LogOut size={18} />
            Sair
          </Button>
        </div>
      </aside>

      <main className="min-w-0 flex-1 px-4 pb-20 sm:px-6 lg:px-10">
        <div className="mx-auto max-w-screen-2xl">
          <header className="flex h-14 items-center justify-between gap-3 border-b border-[#293244] text-sm text-slate-400 md:h-18">
            <div className="flex min-w-0 items-center gap-3">
              {!sidebarOpen && (
                <Button
                  type="button"
                  variant="subtle"
                  icon
                  className="border-transparent"
                  aria-label="Abrir menu lateral"
                  aria-controls="app-sidebar"
                  aria-expanded={sidebarOpen}
                  onClick={() => setSidebarOpen(true)}
                >
                  <Menu size={21} />
                </Button>
              )}

              <span className="truncate">Painel de controle</span>
            </div>

            <div className="flex shrink-0 items-center gap-3">
              {DEBUG && <FloatingDebugControls />}
              <FloatingPlayerHeaderTrigger />
              <span className="flex shrink-0 items-center gap-2">
                <Plug size={15} />
                TeamSpeak 6
              </span>
            </div>
          </header>

          <Routes>
            <Route path="/" element={<Dashboard />} />
            <Route path="/sounds" element={<Sounds />} />
            <Route path="/music" element={<Music />} />
            <Route path="/videos" element={<Videos />} />
            <Route path="/commands" element={<Commands />} />
            <Route path="/voice-triggers" element={<VoiceTriggers />} />
            <Route path="/teamspeak" element={<TeamSpeak />} />
            <Route path="/history" element={<HistoryList />} />
            <Route path="/diagnostics" element={<Diagnostics />} />
            <Route path="/settings" element={<SettingsView />} />
          </Routes>
        </div>
      </main>

      <FloatingMediaPlayer />
    </div>
  );
}
