import { expect, it } from 'vitest';
import { claudeModels } from './claudeModels';

const row = (id: string, resolvedId?: string) => ({
  id, resolvedId, name: id, isDefault: id === 'default', efforts: [], defaultEffort: '', description: '',
});

it('keeps the account default and one selectable entry per version, with its own efforts', () => {
  const opus = 'claude-opus-5-6';
  const sonnet = 'claude-sonnet-5-6';
  const choices = claudeModels([
    row('default', opus), row('opus', opus), row('claude-opus-5-5'), row('sonnet', sonnet),
    row('haiku'), { ...row(opus), efforts: ['high'] }, row(sonnet),
  ]);
  expect(choices.list.map((m) => m.id)).toEqual(['default', opus, 'claude-opus-5-5', sonnet, 'haiku']);
  expect(choices.list[1].efforts).toEqual(['high']);
  expect(choices.sonnet).toBe(sonnet);
});
