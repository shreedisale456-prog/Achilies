export interface ApprovedModelEntry {
  id: string;
  label: string;
  role?: string;
}

export const APPROVED_FREE_TEXT_MODELS: ApprovedModelEntry[] = [
  {
    id: "nvidia/nemotron-3.5-super-vl:free",
    label: "Nemotron 3.5 Super VL (free)",
    role: "Primary",
  },
  {
    id: "~z-ai/glm-latest:free",
    label: "GLM Latest (free)",
  },
  {
    id: "z-ai/glm-5.3:free",
    label: "GLM 5.3 (free)",
  },
  {
    id: "nvidia/nemotron-3.5-lightning:free",
    label: "Nemotron 3.5 Lightning (free)",
  },
  {
    id: "nvidia/nemotron-3-ultra-550b-a55b:free",
    label: "Nemotron 3 Ultra (free)",
  },
  {
    id: "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
    label: "Nemotron 3 Nano Omni (free)",
  },
];

export function isFreeOrLocalModel(id: string): boolean {
  const low = id.trim().toLowerCase();
  if (!low) return false;
  return (
    low.endsWith(":free") ||
    low.startsWith("ollama/") ||
    low.startsWith("lmstudio/") ||
    low.startsWith("local/") ||
    low.startsWith("whisper") ||
    low.includes("127.0.0.1") ||
    low.includes("localhost")
  );
}

export function formatModelLabel(rawId: string | null | undefined): string {
  if (!rawId) return "Nemotron 3.5 Super VL (free)";
  const clean = rawId.trim();
  const hit = APPROVED_FREE_TEXT_MODELS.find((m) => m.id === clean);
  if (hit) return hit.label;
  // Strip any provider prefix (e.g. openrouter:) for clean pill display
  const noProv = clean.includes(":") && clean.indexOf(":") < clean.indexOf("/")
    ? clean.slice(clean.indexOf(":") + 1).trim()
    : clean;
  const tail = noProv.includes("/") ? noProv.slice(noProv.indexOf("/") + 1) : noProv;
  return tail;
}
