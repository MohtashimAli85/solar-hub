export type AiProviderInfo = {
  id: string;
  label: string;
  needsKey: boolean;
  keyOptional?: boolean;
  needsUrl: boolean;
  defaultUrl: string;
  keyHint: string;
};

export const AI_PROVIDERS: AiProviderInfo[] = [
  { id: "gemini", label: "Google Gemini", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "AIza…" },
  { id: "groq", label: "Groq", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "gsk_…" },
  { id: "openai", label: "OpenAI", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "sk-…" },
  { id: "anthropic", label: "Anthropic", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "sk-ant-…" },
  { id: "mistral", label: "Mistral", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "API key" },
  { id: "deepseek", label: "DeepSeek", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "sk-…" },
  { id: "xai", label: "xAI", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "xai-…" },
  { id: "openrouter", label: "OpenRouter", needsKey: true, needsUrl: false, defaultUrl: "", keyHint: "sk-or-…" },
  { id: "ollama", label: "Ollama (local)", needsKey: false, needsUrl: true, defaultUrl: "http://localhost:11434/v1", keyHint: "" },
  { id: "lmstudio", label: "LM Studio (local)", needsKey: false, needsUrl: true, defaultUrl: "http://localhost:1234/v1", keyHint: "" },
  { id: "custom", label: "Custom (OpenAI-compatible)", needsKey: true, keyOptional: true, needsUrl: true, defaultUrl: "", keyHint: "Optional" },
];

export function providerInfo(id: string): AiProviderInfo {
  return AI_PROVIDERS.find((entry) => entry.id === id) ?? AI_PROVIDERS[0];
}
