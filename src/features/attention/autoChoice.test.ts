import { describe, expect, it } from 'vitest';
import { en } from '../../i18n/en';
import { it as italian } from '../../i18n/it';
import type { Interaction } from '../../protocol/types';
import { chooseAnother, USE_AUTO_CHOICE } from './AutoChoiceCard';
import { autoChoiceLabel, autoChoiceOf } from './quota';

const facts = { provider: 'gpt', account: 'ChatGPT Pro', accountId: 'g', model: 'gpt-astra', modelName: 'Astra 6.2', effort: 'ultra', personalized: true, weaker: false };
const request = (autoChoice: unknown, kind: Interaction['kind'] = 'auto-choice') => ({ id: 'q', questions: [], kind, autoChoice }) as unknown as Interaction;

describe("Auto's choice", () => {
  it('reads the facts the daemon sends and nothing malformed', () => {
    expect(autoChoiceOf(request(facts))).toEqual(facts);
    expect(autoChoiceOf(request({ ...facts, problem: 'Choose another model.' }))?.problem).toBe('Choose another model.');
    expect(autoChoiceOf(request({ ...facts, personalized: 'yes' }))).toBeNull();
    expect(autoChoiceOf(request({ ...facts, provider: 'unknown' }))).toBeNull();
    expect(autoChoiceOf(request(facts, 'quota-fallback'))).toBeNull();
  });

  it('names the model and reasoning in the app language', () => {
    expect(italian.autoChoice.choice(autoChoiceLabel(italian, facts), facts.account)).toBe('Lumen ha scelto Astra 6.2 · ultra su ChatGPT Pro per questa richiesta.');
    expect(autoChoiceLabel(en, { modelName: 'Haiku 5.5', effort: '' })).toBe('Haiku 5.5 · default effort');
    expect(autoChoiceLabel(en, { modelName: 'Sol‮', effort: 'high' })).toBe('Sol\\u202e · high');
  });

  it('answers with the option labels and the picked route the daemon checks', () => {
    expect(USE_AUTO_CHOICE).toEqual({ choice: ['Use'], route: [] });
    const answer = chooseAnother({ accountId: 'g', model: 'gpt-sol', effort: 'high' });
    expect(answer.choice).toEqual(['Choose another']);
    expect(JSON.parse(answer.route[0])).toEqual({ accountId: 'g', model: 'gpt-sol', effort: 'high' });
  });
});
