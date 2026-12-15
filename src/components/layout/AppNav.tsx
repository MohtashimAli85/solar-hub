import { Battery, BrainCircuit, Gauge, Moon, Plug, Power, Search, Settings, Sun } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import type { Theme } from "@/hooks/useTheme";
import { SEARCH_KEYS } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { SolarHubMark } from "./SolarHubMark";

export type Tab = "dashboard" | "battery" | "inverter" | "automation" | "devices" | "switches" | "settings";

export const TABS: { id: Tab; label: string; icon: typeof Gauge }[] = [
  { id: "dashboard", label: "Dashboard", icon: Gauge },
  { id: "battery", label: "Battery", icon: Battery },
  { id: "inverter", label: "Inverter", icon: Sun },
  { id: "automation", label: "Automation", icon: BrainCircuit },
  { id: "devices", label: "Devices", icon: Plug },
  { id: "switches", label: "Switches", icon: Power },
  { id: "settings", label: "Settings", icon: Settings },
];

/** A phone on its own has no automation or household pages; it does run its own Switches. */
export const LOCAL_TABS = TABS.filter(({ id }) => id !== "automation" && id !== "devices");

/** A WatchPower inverter has no battery, automation or advanced pages here. */
export const WATCHPOWER_TABS = TABS.filter(({ id }) => id === "dashboard" || id === "devices" || id === "switches" || id === "settings");

interface NavProps {
  tab: Tab;
  onSelect: (tab: Tab) => void;
  tabs?: typeof TABS;
}

interface SearchProps {
  onSearch: () => void;
}

interface ThemeProps {
  theme: Theme;
  onToggleTheme: () => void;
}

function Logo() {
  return (
    <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary text-primary-foreground">
      <SolarHubMark className="size-5" />
    </span>
  );
}

function SearchIconButton({ onSearch }: SearchProps) {
  return (
    <Button variant="ghost" size="icon" onClick={onSearch} aria-label="Search" data-tour="search">
      <Search className="size-4" />
    </Button>
  );
}

function ThemeButton({ theme, onToggleTheme }: ThemeProps) {
  return (
    <Button
      variant="ghost"
      size="icon"
      onClick={onToggleTheme}
      aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
    >
      {theme === "dark" ? <Sun className="size-4" /> : <Moon className="size-4" />}
    </Button>
  );
}

export function Sidebar({ tab, onSelect, tabs = TABS, theme, onToggleTheme, device, onSearch }: NavProps & ThemeProps & SearchProps & { device?: ReactNode }) {
  return (
    <aside className="hidden w-52 shrink-0 flex-col border-r border-border bg-card lg:flex">
      <div className="flex items-center gap-2 px-4 py-5">
        <Logo />
        <div>
          <p className="text-sm font-semibold leading-tight">Solar Hub</p>
          <p className="text-xs text-muted-foreground">battery + inverter</p>
        </div>
      </div>
      <div className="px-3 pb-3">
        <Button variant="outline" onClick={onSearch} data-tour="search" className="w-full justify-start gap-2 font-normal text-muted-foreground">
          <Search className="size-4" />
          Search
          <Kbd className="ml-auto">{SEARCH_KEYS}</Kbd>
        </Button>
      </div>
      {device ? <div className="px-3 pb-4">{device}</div> : null}
      <nav className="flex flex-col gap-1 px-2">
        {tabs.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => onSelect(id)}
            aria-current={tab === id ? "page" : undefined}
            className={cn(
              "flex items-center gap-2.5 rounded-md px-3 py-2 text-sm font-medium transition-colors",
              tab === id
                ? "bg-accent text-accent-foreground"
                : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
            )}
          >
            <Icon className="size-4" />
            {label}
          </button>
        ))}
      </nav>
      <div className="mt-auto flex items-center justify-between px-4 py-4">
        <p className="text-xs text-muted-foreground">Theme</p>
        <ThemeButton theme={theme} onToggleTheme={onToggleTheme} />
      </div>
    </aside>
  );
}

export function NavRail({ tab, onSelect, tabs = TABS, theme, onToggleTheme, onSearch }: NavProps & ThemeProps & SearchProps) {
  return (
    <aside className="hidden w-20 shrink-0 flex-col items-center border-r border-border bg-card py-4 md:flex lg:hidden">
      <Logo />
      <nav className="mt-6 flex flex-col gap-1">
        {tabs.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => onSelect(id)}
            aria-current={tab === id ? "page" : undefined}
            className={cn(
              "flex w-16 flex-col items-center gap-1 rounded-md py-2 text-micro font-medium transition-colors",
              tab === id
                ? "bg-accent text-accent-foreground"
                : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
            )}
          >
            <Icon className="size-5" />
            {label}
          </button>
        ))}
      </nav>
      <div className="mt-auto flex flex-col items-center gap-1">
        <SearchIconButton onSearch={onSearch} />
        <ThemeButton theme={theme} onToggleTheme={onToggleTheme} />
      </div>
    </aside>
  );
}

const BOTTOM_TABS_MAX = 5;
const HEADER_TABS = TABS.filter(({ id }) => id === "switches" || id === "settings");

export function MobileHeader({ tab, onSelect, tabs = TABS, theme, onToggleTheme, device, onSearch }: NavProps & ThemeProps & SearchProps & { device?: ReactNode }) {
  const overflow = tabs.length > BOTTOM_TABS_MAX ? HEADER_TABS.filter(({ id }) => tabs.some((entry) => entry.id === id)) : [];
  return (
    <header className="flex items-center justify-between border-b border-border bg-card gap-2 px-4 pb-2 pt-[max(0.5rem,env(safe-area-inset-top))] md:hidden">
      <div className="flex shrink-0 items-center gap-2">
        <Logo />
        <p className="text-sm font-semibold max-[399px]:hidden">Solar Hub</p>
      </div>
      <div className="flex min-w-0 items-center gap-1 min-[400px]:gap-2">
        {device}
        <SearchIconButton onSearch={onSearch} />
        <ThemeButton theme={theme} onToggleTheme={onToggleTheme} />
        {overflow.map(({ id, label, icon: Icon }) => (
          <Button
            key={id}
            variant="ghost"
            size="icon"
            onClick={() => onSelect(id)}
            aria-label={label}
            aria-current={tab === id ? "page" : undefined}
            className={cn(tab === id && "bg-accent text-accent-foreground")}
          >
            <Icon className="size-4" />
          </Button>
        ))}
      </div>
    </header>
  );
}

export function BottomNav({ tab, onSelect, tabs = TABS }: NavProps) {
  const shown = tabs.length > BOTTOM_TABS_MAX ? tabs.filter(({ id }) => id !== "settings" && id !== "switches") : tabs;
  return (
    <nav className="shrink-0 border-t border-border bg-card pb-[env(safe-area-inset-bottom)] md:hidden">
      <div className="grid" style={{ gridTemplateColumns: `repeat(${shown.length}, minmax(0, 1fr))` }}>
        {shown.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            onClick={() => onSelect(id)}
            aria-current={tab === id ? "page" : undefined}
            className={cn(
              "flex h-16 flex-col items-center justify-center gap-1 text-micro font-medium transition-colors",
              tab === id ? "text-foreground" : "text-muted-foreground",
            )}
          >
            <span
              className={cn(
                "flex h-7 w-14 items-center justify-center rounded-full transition-colors",
                tab === id && "bg-accent text-accent-foreground",
              )}
            >
              <Icon className="size-5" />
            </span>
            <span className="whitespace-nowrap tracking-tight">{label}</span>
          </button>
        ))}
      </div>
    </nav>
  );
}
