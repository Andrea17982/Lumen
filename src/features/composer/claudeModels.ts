import type { ModelInfo } from '../../protocol/types';

/** Use the version's own ID and efforts, preserving the CLI's ordering and account default. */
export function claudeModels(rows: ModelInfo[]) {
  const byId = new Map(rows.map((m) => [m.id, m]));
  const choices = new Map<string, ModelInfo>();
  for (const row of rows) {
    const exact = row.resolvedId?.startsWith(`claude-${row.id}-`) ? byId.get(row.resolvedId) : undefined;
    const model = exact ?? row;
    choices.set(model.id, model);
  }
  return { list: [...choices.values()], sonnet: byId.get('sonnet')?.resolvedId ?? 'sonnet' };
}
