import {
  Activity,
  AudioLines,
  ChevronDown,
  Command,
  History,
  LogOut,
  Mic2,
  Package,
  Play,
  Plug,
  Settings,
  SlidersHorizontal,
  Users,
  Video,
} from "lucide-react";
import { NavLink, Route, Routes, useLocation } from "react-router-dom";

import { usePlaybackEvents } from "../hooks/usePlaybackEvents";
import { api } from "../lib/api";
import { cx } from "../lib/class-names";
import { Commands } from "../pages/commands";
import { Dashboard } from "../pages/dashboard";
import { History as HistoryList } from "../pages/history";
import { Music } from "../pages/music";
import { Settings as SettingsView } from "../pages/settings";
import { Sounds } from "../pages/sounds";
import { TeamSpeak } from "../pages/teamspeak";
import { Videos } from "../pages/videos";
import { VoiceModels } from "../pages/voice-models";
import { VoiceTriggers } from "../pages/voice-triggers";

const navBeforeVoice = [
  ["/", "Dashboard", Activity],
  ["/sounds", "Soundboard", AudioLines],
  ["/music", "Music Player", Play],
  ["/videos", "Vídeos", Video],
  ["/commands", "Comandos", Command],
] as const;

const navAfterVoice = [
  ["/teamspeak", "TeamSpeak", Users],
  ["/history", "Histórico", History],
  ["/settings", "Configurações", Settings],
] as const;

const linkBase =
  "flex shrink-0 items-center gap-3 rounded-lg px-3 py-2.5 text-slate-400 transition-colors hover:bg-[#1f2c46] hover:text-slate-50";

export function Shell() {
  usePlaybackEvents();

  const currentLocation = useLocation();
  const voiceActive =
    currentLocation.pathname.startsWith("/voice-triggers") ||
    currentLocation.pathname.startsWith("/voice-models");

  return (
    <div className="min-h-screen md:flex">
      <aside className="flex flex-col border-b border-[#293244] bg-[#101725] px-4 py-5 md:sticky md:top-0 md:h-screen md:w-60 md:shrink-0 md:border-b-0 md:border-r md:py-6">
        <div className="flex items-center gap-3 px-3 pb-4 text-lg md:pb-8">
          <img
            src="/assets/logo/logo-colorida.png.png"
            alt=""
            width={138}
            height={118}
            className="h-10 w-auto shrink-0"
          />
          <strong>SoundBot</strong>
        </div>
        <nav className="flex gap-1 overflow-x-auto md:grid md:overflow-visible">
          {navBeforeVoice.map(([path, label, Icon]) => (
            <NavLink
              key={path}
              to={path}
              end={path === "/"}
              className={({ isActive }) => cx(linkBase, isActive && "bg-[#1f2c46] text-slate-50")}
            >
              <Icon size={18} />
              {label}
            </NavLink>
          ))}
          <div className="group relative shrink-0">
            <NavLink
              to="/voice-triggers"
              className={cx(linkBase, voiceActive && "bg-[#1f2c46] text-slate-50")}
            >
              <Mic2 size={18} />
              <span className="flex-1">Voice Triggers</span>
              <ChevronDown
                size={15}
                className="transition-transform group-hover:rotate-180 group-focus-within:rotate-180"
              />
            </NavLink>
            <div
              className={cx(
                "hidden flex-col gap-1 pt-1 pl-4 group-hover:flex group-focus-within:flex",
                voiceActive && "flex",
              )}
              role="group"
              aria-label="Submenu Voice Triggers"
            >
              <NavLink
                to="/voice-triggers"
                end
                className={({ isActive }) =>
                  cx(
                    "flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm text-slate-400 transition-colors hover:bg-[#1f2c46] hover:text-slate-50",
                    isActive && "bg-[#1f2c46] text-slate-50",
                  )
                }
              >
                <SlidersHorizontal size={15} />
                Configurar
              </NavLink>
              <NavLink
                to="/voice-models"
                end
                className={({ isActive }) =>
                  cx(
                    "flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm text-slate-400 transition-colors hover:bg-[#1f2c46] hover:text-slate-50",
                    isActive && "bg-[#1f2c46] text-slate-50",
                  )
                }
              >
                <Package size={15} />
                Modelos
              </NavLink>
            </div>
          </div>
          {navAfterVoice.map(([path, label, Icon]) => (
            <NavLink
              key={path}
              to={path}
              className={({ isActive }) => cx(linkBase, isActive && "bg-[#1f2c46] text-slate-50")}
            >
              <Icon size={18} />
              {label}
            </NavLink>
          ))}
        </nav>
        <button
          className={cx(linkBase, "mt-auto hidden cursor-pointer md:flex")}
          onClick={async () => {
            await api("/auth/logout", "POST");
            location.reload();
          }}
        >
          <LogOut size={18} /> Sair
        </button>
      </aside>
      <main className="min-w-0 flex-1 px-4 pb-20 sm:px-6 lg:px-10">
        <div className="mx-auto max-w-screen-2xl">
          <div className="flex h-14 items-center justify-between border-b border-[#293244] text-sm text-slate-400 md:h-18">
            <span>Painel de controle</span>
            <span className="flex items-center gap-2">
              <Plug size={15} /> TeamSpeak 6
            </span>
          </div>
          <Routes>
            <Route path="/" element={<Dashboard />} />
            <Route path="/sounds" element={<Sounds />} />
            <Route path="/music" element={<Music />} />
            <Route path="/videos" element={<Videos />} />
            <Route path="/commands" element={<Commands />} />
            <Route path="/voice-triggers" element={<VoiceTriggers />} />
            <Route path="/voice-models" element={<VoiceModels />} />
            <Route path="/teamspeak" element={<TeamSpeak />} />
            <Route path="/history" element={<HistoryList />} />
            <Route path="/settings" element={<SettingsView />} />
          </Routes>
        </div>
      </main>
    </div>
  );
}
