import { describe, expect, it } from 'vitest';

import { iniFileName } from '$lib/utils/ini';

describe('iniFileName', () => {
  it('slugifies the recipe name', () => {
    expect(iniFileName('Qwen3 35B Q4 [fast]')).toBe('qwen3-35b-q4-fast.ini');
  });

  it('strips path separators and leading/trailing punctuation', () => {
    expect(iniFileName('../etc/passwd')).toBe('etc-passwd.ini');
  });

  it('falls back when nothing usable is left', () => {
    expect(iniFileName('🦙🦙')).toBe('recipe.ini');
  });
});
