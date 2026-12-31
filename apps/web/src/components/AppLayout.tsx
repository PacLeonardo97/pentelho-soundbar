import {
  Activity,
  AudioLines,
  Command,
  Headphones,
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
import { useEffect, useRef, useState } from "react";
import { NavLink, Route, Routes } from "react-router-dom";

import { usePlaybackEvents } from "../hooks/usePlaybackEvents";
import { api, DEBUG } from "../lib/api";
import { cx } from "../lib/class-names";
import { Commands } from "../pages/commands";
import { Dashboard } from "../pages/dashboard";
import { Diagnostics } from "../pages/diagnostics";
import { Discord } from "../pages/discord";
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
import { UpdateAvailableBanner } from "./UpdateAvailableBanner";

const SIDEBAR_STORAGE_KEY = "soundbot:sidebar:open";

const navGroups = [
  { label: null, items: [["/", "Visão geral", Activity]] },
  {
    label: "Reprodução",
    items: [
      ["/sounds", "Sons", AudioLines],
      ["/music", "Música", Play],
      ["/videos", "Vídeos", Video],
      ["/history", "Histórico", History],
    ],
  },
  {
    label: "TeamSpeak",
    items: [
      ["/teamspeak", "Conexão ao TeamSpeak", Users],
      ["/discord", "Discord", Headphones],
      ["/commands", "Comandos", Command],
      ["/voice-triggers", "Comandos de voz", Mic2],
    ],
  },
  {
    label: "Administração",
    items: [
      ["/settings", "Configurações", Settings],
      ["/diagnostics", "Diagnóstico", HeartPulse],
    ],
  },
] as const;

const linkBase =
  "flex shrink-0 items-center gap-3 rounded-lg px-3 py-2.5 text-slate-400 transition-colors motion-reduce:transition-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-indigo-300 hover:bg-[#1f2c46] hover:text-slate-50";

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

  const [mobile, setMobile] = useState(() => window.matchMedia("(width < 768px)").matches);
  const sidebar = useRef<HTMLElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const closer = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLElement>(null);
  const focusAfterClose = useRef<"menu" | "content" | undefined>(undefined);

  useEffect(() => {
    const query = window.matchMedia("(width < 768px)");
    const update = () => setMobile(query.matches);
    query.addEventListener("change", update);

    return () => query.removeEventListener("change", update);
  }, []);

  useEffect(() => {
    if (sidebarOpen && mobile) closer.current?.focus();
    if (sidebarOpen || !focusAfterClose.current) return;
    (focusAfterClose.current === "content" ? content.current : opener.current)?.focus({
      preventScroll: true,
    });
    focusAfterClose.current = undefined;
  }, [mobile, sidebarOpen]);

  function closeMenu(target: "menu" | "content" = "menu") {
    focusAfterClose.current = target;
    setSidebarOpen(false);
  }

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
      if (mobile && event.key === "Tab" && !event.defaultPrevented) {
        const controls = sidebar.current?.querySelectorAll<HTMLElement>(
          "a[href], button:not([disabled])",
        );
        const first = controls?.item(0);
        const last = controls?.item(controls.length - 1);
        if (first && last && document.activeElement === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last : first).focus();
        }
      }

      if (mobile && event.key === "Escape" && !event.defaultPrevented) {
        focusAfterClose.current = "menu";
        setSidebarOpen(false);
      }
    }

    window.addEventListener("keydown", handleKeyDown);

    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [mobile, sidebarOpen]);

  return (
    <div className="min-h-dvh md:flex">
      <a
        href="#app-content"
        hidden={mobile && sidebarOpen}
        className="sr-only z-[60] rounded bg-slate-900 p-3 text-white focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Ir para o conteúdo
      </a>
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
          onClick={() => closeMenu()}
        />
      )}

      <aside
        ref={sidebar}
        id="app-sidebar"
        role={mobile && sidebarOpen ? "dialog" : undefined}
        aria-modal={mobile && sidebarOpen ? true : undefined}
        aria-label="Menu lateral"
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
            ref={closer}
            className="size-8 border-transparent"
            aria-label="Fechar menu lateral"
            aria-controls="app-sidebar"
            aria-expanded={sidebarOpen}
            onClick={() => closeMenu()}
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
          {navGroups.map((group) => (
            <div key={group.label ?? "overview"}>
              {group.label && (
                <p className="mt-4 mb-1 px-3 text-xs font-semibold text-slate-300">{group.label}</p>
              )}
              {group.items.map(([path, label, Icon]) => (
                <NavLink
                  key={path}
                  to={path}
                  end={path === "/"}
                  onClick={() => {
                    if (window.matchMedia("(width < 768px)").matches) {
                      closeMenu("content");
                    }
                  }}
                  className={({ isActive }) =>
                    cx(linkBase, isActive && "bg-[#1f2c46] text-slate-50")
                  }
                >
                  <Icon size={18} className="shrink-0" />

                  <span className="min-w-0 break-words">{label}</span>
                </NavLink>
              ))}
            </div>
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

      <main
        id="app-content"
        ref={content}
        tabIndex={-1}
        inert={mobile && sidebarOpen}
        className="min-w-0 flex-1 px-4 pb-20 sm:px-6 lg:px-10"
      >
        <div className="mx-auto max-w-screen-2xl">
          <header className="flex min-h-14 flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-[#293244] py-2 text-sm text-slate-400 md:min-h-18">
            <div className="flex min-w-0 items-center gap-3">
              {!sidebarOpen && (
                <Button
                  ref={opener}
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

            <div className="flex min-w-0 flex-wrap items-center gap-3">
              {DEBUG && <FloatingDebugControls />}
              <FloatingPlayerHeaderTrigger />
              <span className="flex shrink-0 items-center gap-2">
                <Plug size={15} />
                TeamSpeak 6
              </span>
            </div>
          </header>

          <div className="mt-4">
            <UpdateAvailableBanner />
          </div>

          <Routes>
            <Route path="/" element={<Dashboard />} />
            <Route path="/sounds" element={<Sounds />} />
            <Route path="/music" element={<Music />} />
            <Route path="/videos" element={<Videos />} />
            <Route path="/commands" element={<Commands />} />
            <Route path="/voice-triggers" element={<VoiceTriggers />} />
            <Route path="/teamspeak" element={<TeamSpeak />} />
            <Route path="/discord" element={<Discord />} />
            <Route path="/history" element={<HistoryList />} />
            <Route path="/diagnostics" element={<Diagnostics />} />
            <Route path="/settings" element={<SettingsView />} />
          </Routes>
        </div>
      </main>

      <div inert={mobile && sidebarOpen}>
        <FloatingMediaPlayer />
      </div>
    </div>
  );
}
