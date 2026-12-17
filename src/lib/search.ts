function wordScore(token: string, word: string): number {
  if (word.startsWith(token)) return 1;
  if (word.includes(token)) return 0.6;
  if (token.length < 4 || word.length > token.length + 3) return 0;
  let at = 0;
  for (const char of word) if (char === token[at]) at += 1;
  return at === token.length ? 0.3 : 0;
}

export function searchScore(search: string, words: string[]): number {
  const tokens = search.toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return 1;
  const parts = words.flatMap((entry, index) => entry.toLowerCase().split(/[\s.\-/]+/).filter(Boolean).map((word) => ({ word, weight: index === 0 ? 1.5 : 1 })));
  let total = 0;
  for (const token of tokens) {
    const best = Math.max(0, ...parts.map(({ word, weight }) => wordScore(token, word) * weight));
    if (best === 0) return 0;
    total += best;
  }
  return total / tokens.length;
}

export function paletteFilter(value: string, search: string, keywords?: string[]): number {
  return searchScore(search, keywords && keywords.length > 0 ? keywords : [value]);
}
