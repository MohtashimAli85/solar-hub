import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronUp, Loader2, Plus, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Label } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { FormFooter } from "@/components/settings/SettingsForms";
import { useCanEdit } from "@/hooks/useCanEdit";
import { AI_PROVIDERS, providerInfo } from "@/lib/aiProviders";
import { getAiAutomationStatus, getAiProviders, listAiProviderModels, saveAiProviders, testAiProvider } from "@/lib/tauri";
import type { AiProviderEntry, AiProviderInput } from "@/lib/types";

export const AI_PROVIDERS_KEY = ["ai", "providers"] as const;
export const AI_STATUS_KEY = ["ai", "status"] as const;

const RECOMMENDED = "__recommended__";

type Draft = {
  uid: string;
  id: string | null;
  provider: string;
  model: string;
  baseUrl: string;
  apiKey: string;
  hasKey: boolean;
};

let counter = 0;
const nextUid = () => `draft-${++counter}`;

function fromEntry(entry: AiProviderEntry): Draft {
  return {
    uid: nextUid(),
    id: entry.id,
    provider: entry.provider,
    model: entry.model ?? "",
    baseUrl: entry.baseUrl ?? "",
    apiKey: "",
    hasKey: entry.hasKey,
  };
}

function toInput(draft: Draft): AiProviderInput {
  return {
    id: draft.id,
    provider: draft.provider,
    model: draft.model.trim() || null,
    baseUrl: draft.baseUrl.trim() || null,
    apiKey: draft.apiKey.trim() || null,
  };
}

function problem(draft: Draft): string | null {
  const info = providerInfo(draft.provider);
  if (info.needsUrl && !draft.baseUrl.trim()) return "Enter the server address.";
  if (info.needsKey && !info.keyOptional && !draft.apiKey.trim() && !draft.hasKey) return "Paste an API key.";
  return null;
}

export function useAiProviders() {
  const canEdit = useCanEdit();
  return useQuery({ queryKey: AI_PROVIDERS_KEY, queryFn: getAiProviders, enabled: canEdit });
}

export function AiAutomationBadge() {
  const canEdit = useCanEdit();
  const status = useQuery({ queryKey: AI_STATUS_KEY, queryFn: getAiAutomationStatus, enabled: canEdit });
  if (!canEdit || !status.data) return null;
  return (
    <div className="space-y-1.5">
      <Badge variant={status.data.enabled ? "success" : "secondary"}>
        Automation {status.data.enabled ? "ON" : "OFF"}
      </Badge>
      {status.data.enabled ? null : (
        <p className="text-xs text-muted-foreground">
          No AI provider is set up, so nothing is switched automatically. Readings and alerts keep working. Add a provider below to turn the automation on.
        </p>
      )}
    </div>
  );
}

function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(value), ms);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return debounced;
}

function useModels(draft: Draft) {
  const info = providerInfo(draft.provider);
  const key = useDebounced(draft.apiKey.trim(), 600);
  const baseUrl = useDebounced(draft.baseUrl.trim(), 600);
  const eligible = info.needsKey ? Boolean(key) || (draft.hasKey && draft.id !== null) : Boolean(baseUrl);
  const [models, setModels] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    if (!eligible) {
      setModels([]);
      setNote(null);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setNote(null);
    listAiProviderModels({
      id: draft.id,
      provider: draft.provider,
      model: null,
      baseUrl: baseUrl || null,
      apiKey: key || null,
    })
      .then((result) => {
        if (cancelled) return;
        setModels(result.ok ? result.models : []);
        setNote(result.ok ? null : result.message);
      })
      .catch((caught) => {
        if (cancelled) return;
        setModels([]);
        setNote(String(caught));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [eligible, draft.id, draft.provider, key, baseUrl]);

  return { models, loading, note };
}

function ProviderRow({
  draft,
  index,
  total,
  disabled,
  onChange,
  onMove,
  onRemove,
}: {
  draft: Draft;
  index: number;
  total: number;
  disabled: boolean;
  onChange: (patch: Partial<Draft>) => void;
  onMove: (direction: -1 | 1) => void;
  onRemove: () => void;
}) {
  const info = providerInfo(draft.provider);
  const { models, loading, note } = useModels(draft);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const issue = problem(draft);
  const showUrl = info.needsUrl || draft.baseUrl.trim() !== "";
  const modelOptions = draft.model && !models.includes(draft.model) ? [draft.model, ...models] : models;
  const prefix = `ai-${draft.uid}`;

  const changeProvider = (provider: string) => {
    if (provider === draft.provider) return;
    const next = providerInfo(provider);
    onChange({ provider, id: null, hasKey: false, apiKey: "", model: "", baseUrl: next.defaultUrl });
    setResult(null);
  };

  const test = async () => {
    setTesting(true);
    setResult(null);
    try {
      setResult(await testAiProvider(toInput(draft)));
    } catch (caught) {
      setResult({ ok: false, message: String(caught) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <li className="space-y-3 rounded-md border border-border p-3">
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium">
          {index + 1}. {info.label}
        </span>
        <div className="flex items-center gap-1">
          <Button type="button" size="icon" variant="ghost" disabled={disabled || index === 0} onClick={() => onMove(-1)} aria-label="Move up">
            <ChevronUp />
          </Button>
          <Button type="button" size="icon" variant="ghost" disabled={disabled || index === total - 1} onClick={() => onMove(1)} aria-label="Move down">
            <ChevronDown />
          </Button>
          <Button type="button" size="sm" variant="ghost" disabled={disabled} onClick={onRemove}>
            <Trash2 /> Remove
          </Button>
        </div>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <div className="space-y-1.5">
          <Label htmlFor={`${prefix}-provider`}>Provider</Label>
          <Select value={draft.provider} onValueChange={(value) => changeProvider(value ?? draft.provider)}>
            <SelectTrigger id={`${prefix}-provider`} className="w-full">
              <SelectValue>{info.label}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              {AI_PROVIDERS.map((entry) => (
                <SelectItem key={entry.id} value={entry.id}>
                  {entry.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {info.needsKey ? (
          <div className="space-y-1.5">
            <Label htmlFor={`${prefix}-key`}>API key</Label>
            <Input
              id={`${prefix}-key`}
              type="password"
              autoComplete="off"
              placeholder={draft.hasKey ? "Saved, leave blank to keep" : info.keyHint}
              value={draft.apiKey}
              onChange={(event) => onChange({ apiKey: event.target.value })}
            />
          </div>
        ) : null}
        {showUrl ? (
          <div className="space-y-1.5 sm:col-span-2">
            <Label htmlFor={`${prefix}-url`}>Server address</Label>
            <Input
              id={`${prefix}-url`}
              autoComplete="off"
              placeholder="https://example.com/v1"
              value={draft.baseUrl}
              onChange={(event) => onChange({ baseUrl: event.target.value })}
            />
          </div>
        ) : null}
        <div className="space-y-1.5">
          <Label htmlFor={`${prefix}-model`}>Model</Label>
          <Select
            value={draft.model || RECOMMENDED}
            onValueChange={(value) => onChange({ model: !value || value === RECOMMENDED ? "" : value })}
          >
            <SelectTrigger id={`${prefix}-model`} className="w-full">
              <SelectValue>{draft.model || "Recommended"}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={RECOMMENDED}>Recommended</SelectItem>
              {modelOptions.map((name) => (
                <SelectItem key={name} value={name}>
                  {name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor={`${prefix}-model-text`}>Or type a model name</Label>
          <Input
            id={`${prefix}-model-text`}
            autoComplete="off"
            placeholder="Recommended"
            value={draft.model}
            onChange={(event) => onChange({ model: event.target.value })}
          />
        </div>
      </div>
      {loading ? <p className="text-xs text-muted-foreground">Loading models…</p> : null}
      {!loading && note ? <p className="text-xs break-words text-muted-foreground">{note}</p> : null}
      {issue ? <p className="text-xs text-destructive">{issue}</p> : null}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" size="sm" variant="outline" disabled={disabled || testing || issue !== null} onClick={() => void test()}>
          {testing ? <Loader2 className="animate-spin" /> : null} Test
        </Button>
        {result ? (
          <p className={result.ok ? "min-w-0 text-xs break-words" : "min-w-0 text-xs break-words text-destructive"}>{result.message}</p>
        ) : null}
      </div>
    </li>
  );
}

export function AiProvidersForm({
  submitLabel = "Save",
  onSaved,
  children,
}: {
  submitLabel?: string;
  onSaved?: (entries: AiProviderEntry[]) => void;
  children?: ReactNode;
}) {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const saved = useAiProviders();
  const [draft, setDraft] = useState<Draft[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const seeded = useMemo(() => saved.data?.map(fromEntry) ?? [], [saved.data]);
  const rows = draft ?? seeded;

  if (!canEdit) {
    return <p className="text-sm text-muted-foreground">AI providers are managed on the Mac.</p>;
  }

  const edit = (next: Draft[]) => {
    setDraft(next);
    setMessage(null);
    setError(null);
  };
  const patch = (uid: string, change: Partial<Draft>) => edit(rows.map((row) => (row.uid === uid ? { ...row, ...change } : row)));
  const move = (index: number, direction: -1 | 1) => {
    const next = [...rows];
    const target = index + direction;
    if (target < 0 || target >= next.length) return;
    [next[index], next[target]] = [next[target], next[index]];
    edit(next);
  };
  const invalid = rows.some((row) => problem(row) !== null);

  const submit = async () => {
    if (invalid) return;
    setBusy(true);
    setMessage(null);
    setError(null);
    try {
      const entries = await saveAiProviders(rows.map(toInput));
      queryClient.setQueryData(AI_PROVIDERS_KEY, entries);
      await queryClient.invalidateQueries({ queryKey: AI_STATUS_KEY });
      setDraft(null);
      setMessage("Saved.");
      onSaved?.(entries);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="space-y-5"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <p className="text-xs text-muted-foreground">
        Groq and Gemini have free tiers. OpenAI, Anthropic and most others charge per use. The automation asks only a few times a day, so the cost stays small. Providers are tried in the order below.
      </p>
      {saved.isLoading ? <p className="text-sm text-muted-foreground">Loading…</p> : null}
      {saved.error ? <p className="text-sm break-words text-destructive">{String(saved.error)}</p> : null}
      {rows.length > 0 ? (
        <ul className="space-y-3">
          {rows.map((row, index) => (
            <ProviderRow
              key={row.uid}
              draft={row}
              index={index}
              total={rows.length}
              disabled={busy}
              onChange={(change) => patch(row.uid, change)}
              onMove={(direction) => move(index, direction)}
              onRemove={() => edit(rows.filter((entry) => entry.uid !== row.uid))}
            />
          ))}
        </ul>
      ) : saved.isLoading ? null : (
        <p className="text-sm text-muted-foreground">No AI provider yet.</p>
      )}
      <Button
        type="button"
        variant="outline"
        disabled={busy}
        onClick={() =>
          edit([...rows, { uid: nextUid(), id: null, provider: "gemini", model: "", baseUrl: "", apiKey: "", hasKey: false }])
        }
      >
        <Plus /> Add provider
      </Button>
      <FormFooter busy={busy} label={submitLabel} disabled={invalid || saved.isLoading} message={message} error={error}>
        {children}
      </FormFooter>
    </form>
  );
}
