import { TZ_PRESETS } from "@/lib/types";

export function computerTimeZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
}

export function timeZoneOptions(current: string): string[] {
  let all: string[] = [...TZ_PRESETS];
  try {
    const listed = (Intl as { supportedValuesOf?: (key: string) => string[] }).supportedValuesOf?.("timeZone");
    if (listed?.length) all = listed;
  } catch {
    all = [...TZ_PRESETS];
  }
  return Array.from(new Set([current, computerTimeZone(), "UTC", ...all].filter(Boolean)));
}
