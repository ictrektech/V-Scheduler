import translations from './locales/additional.json' with { type: 'json' };

export function translateAdditional(catalog, key, locale) {
  const message = translations[catalog]?.[locale]?.[key];
  return typeof message === 'string' ? message : undefined;
}
