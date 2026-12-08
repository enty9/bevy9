/**
 * Matches a keyboard shortcut letter across both Latin remapped layouts (QWERTY/QWERTZ/AZERTY/Dvorak)
 * and non-Latin layouts (e.g. Russian/Cyrillic where `key` is non-ASCII and `code` is physical `KeyZ`).
 */
export function matchesShortcutKey(
  key: string,
  code: string,
  expectedLetter: string,
  expectedCode: string,
): boolean {
  if (/^[a-z]$/i.test(key)) {
    return key.toLowerCase() === expectedLetter.toLowerCase();
  }
  return code === expectedCode;
}
