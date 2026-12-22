import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { en, type I18nKey } from "./en";
import { zh } from "./zh";

export type Lang = "en" | "zh";
export type { I18nKey };

const dictionaries: Record<Lang, Record<I18nKey, string>> = {
  en,
  zh,
};

export function normalizeLang(raw: string | null | undefined): Lang {
  return raw === "zh" ? "zh" : "en";
}

export function translate(
  lang: Lang,
  key: I18nKey,
  vars?: Record<string, string | number>,
): string {
  const dict = dictionaries[lang] ?? dictionaries.en;
  const template = dict[key] ?? dictionaries.en[key] ?? key;
  if (!vars) {
    return template;
  }
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, varName: string) => {
    if (Object.prototype.hasOwnProperty.call(vars, varName)) {
      return String(vars[varName]);
    }
    return match;
  });
}

export interface I18nContextValue {
  lang: Lang;
  setLang: (lang: Lang) => void;
  t: (key: I18nKey, vars?: Record<string, string | number>) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export interface I18nProviderProps {
  children: ReactNode;
  initialLang?: Lang;
  lang?: Lang;
  onLangChange?: (lang: Lang) => void;
}

export function I18nProvider({
  children,
  initialLang = "en",
  lang: controlledLang,
  onLangChange,
}: I18nProviderProps) {
  const [internalLang, setInternalLang] = useState<Lang>(initialLang);
  const lang = controlledLang ?? internalLang;

  useEffect(() => {
    if (controlledLang === undefined) {
      setInternalLang(initialLang);
    }
  }, [initialLang, controlledLang]);

  const setLang = useCallback(
    (next: Lang) => {
      if (controlledLang === undefined) {
        setInternalLang(next);
      }
      onLangChange?.(next);
    },
    [controlledLang, onLangChange],
  );

  const t = useCallback(
    (key: I18nKey, vars?: Record<string, string | number>) => translate(lang, key, vars),
    [lang],
  );

  const value = useMemo<I18nContextValue>(
    () => ({ lang, setLang, t }),
    [lang, setLang, t],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  const [fallbackLang, setFallbackLang] = useState<Lang>("en");
  const fallbackT = useCallback(
    (key: I18nKey, vars?: Record<string, string | number>) =>
      translate(fallbackLang, key, vars),
    [fallbackLang],
  );

  if (ctx) {
    return ctx;
  }

  return {
    lang: fallbackLang,
    setLang: setFallbackLang,
    t: fallbackT,
  };
}
