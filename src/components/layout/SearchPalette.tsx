import { Keyboard, Moon, RefreshCw, Route, Sun } from "lucide-react";
import { useMemo } from "react";
import { TABS, type Tab } from "@/components/layout/AppNav";
import { Button } from "@/components/ui/button";
import { Command, CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandSeparator, CommandShortcut } from "@/components/ui/command";
import type { Theme } from "@/hooks/useTheme";
import { DESTINATIONS, type Destination } from "@/lib/destinations";
import { goTo } from "@/lib/goto";
import { paletteFilter } from "@/lib/search";
import { shortcutList } from "@/lib/shortcuts";
import { isAndroidApp, isDesktop } from "@/lib/transport";

export type SearchView = "all" | "shortcuts";

interface SearchPaletteProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  view: SearchView;
  onViewChange: (view: SearchView) => void;
  tabs: { id: Tab }[];
  theme: Theme;
  onToggleTheme: () => void;
  onRefresh: () => void;
  onTour: () => void;
}

function fits(destination: Destination, tabs: { id: Tab }[]) {
  if (!tabs.some(({ id }) => id === destination.tab)) return false;
  if (destination.solarOnly && !tabs.some(({ id }) => id === "inverter")) return false;
  if (destination.where === "desktop") return isDesktop;
  if (destination.where === "phone") return isAndroidApp;
  return true;
}

export function SearchPalette({ open, onOpenChange, view, onViewChange, tabs, theme, onToggleTheme, onRefresh, onTour }: SearchPaletteProps) {
  const destinations = useMemo(() => {
    const solar = tabs.some(({ id }) => id === "inverter");
    return DESTINATIONS.filter((destination) => fits(destination, tabs)).map((destination) => (solar ? destination : { ...destination, ...destination.watchpower }));
  }, [tabs]);
  const pages = destinations.filter(({ section }) => !section);
  const sections = destinations.filter(({ section }) => section);
  const shortcuts = shortcutList();

  const iconFor = (tab: Tab) => TABS.find(({ id }) => id === tab)?.icon;
  const labelFor = (tab: Tab) => TABS.find(({ id }) => id === tab)?.label;

  const choose = (destination: Destination) => {
    onOpenChange(false);
    void goTo({ tab: destination.tab, section: destination.section });
  };

  const run = (action: () => void) => {
    onOpenChange(false);
    action();
  };

  const destinationItem = (destination: Destination, showPlace: boolean) => {
    const Icon = iconFor(destination.tab);
    return (
      <CommandItem
        key={destination.id}
        value={destination.id}
        keywords={[destination.title, ...destination.keywords]}
        onSelect={() => choose(destination)}
        className="gap-3 text-sm"
      >
        {Icon ? <Icon /> : null}
        <div className="min-w-0 flex-1">
          <p className="font-medium">{destination.title}</p>
          <p className="text-xs text-muted-foreground">{destination.hint}</p>
        </div>
        {showPlace ? <CommandShortcut className="shrink-0 tracking-normal">{labelFor(destination.tab)}</CommandShortcut> : null}
      </CommandItem>
    );
  };

  const shortcutGroup = (
    <CommandGroup heading={shortcuts.heading}>
      {shortcuts.items.map((item) => (
        <CommandItem key={item.id} value={`shortcut-${item.id}`} keywords={[item.title, ...item.keywords]} className="flex-wrap gap-x-3 text-sm">
          <span>{item.title}</span>
          <CommandShortcut className="tracking-normal">{item.keys}</CommandShortcut>
        </CommandItem>
      ))}
    </CommandGroup>
  );

  return (
    <CommandDialog
      open={open}
      onOpenChange={onOpenChange}
      title="Search"
      description="Find a page, a setting or a shortcut."
      className="top-[8%] rounded-lg sm:top-1/3 sm:max-w-lg"
    >
      <Command filter={paletteFilter}>
        <CommandInput autoComplete="off" autoCorrect="off" spellCheck={false} placeholder={view === "shortcuts" ? "Find a shortcut" : "Search for a page or setting"} className="text-sm" />
        <CommandList className="max-h-[60dvh] sm:max-h-96">
          <CommandEmpty>Nothing found. Try a simpler word.</CommandEmpty>
          {view === "shortcuts" ? (
            shortcutGroup
          ) : (
            <>
              <CommandGroup heading="Pages">{pages.map((destination) => destinationItem(destination, false))}</CommandGroup>
              <CommandGroup heading="Settings and devices">{sections.map((destination) => destinationItem(destination, true))}</CommandGroup>
              <CommandGroup heading="Actions">
                <CommandItem value="action-refresh" keywords={["Refresh everything", "reload", "update", "latest"]} onSelect={() => run(onRefresh)} className="gap-3 text-sm">
                  <RefreshCw />
                  Refresh everything
                </CommandItem>
                <CommandItem value="action-tour" keywords={["Show the tour", "help", "guide", "intro", "welcome", "where things are"]} onSelect={() => run(onTour)} className="gap-3 text-sm">
                  <Route />
                  Show the tour
                </CommandItem>
                <CommandItem
                  value="action-theme"
                  keywords={["Switch theme", "dark", "light", "night", "colours", "mode"]}
                  onSelect={() => run(onToggleTheme)}
                  className="gap-3 text-sm"
                >
                  {theme === "dark" ? <Sun /> : <Moon />}
                  Switch theme
                  <CommandShortcut className="tracking-normal">{theme === "dark" ? "To light" : "To dark"}</CommandShortcut>
                </CommandItem>
              </CommandGroup>
              <CommandSeparator />
              {shortcutGroup}
            </>
          )}
        </CommandList>
        {view === "shortcuts" ? (
          <div className="border-t p-2">
            <Button variant="ghost" size="sm" onClick={() => onViewChange("all")}>
              Search everything instead
            </Button>
          </div>
        ) : (
          <div className="flex items-center gap-1.5 border-t p-2">
            <Keyboard className="ml-2 size-3.5 text-muted-foreground" />
            <Button variant="ghost" size="sm" onClick={() => onViewChange("shortcuts")}>
              Show shortcuts
            </Button>
          </div>
        )}
      </Command>
    </CommandDialog>
  );
}
