type VariantMap = Record<string, Record<string, object>>;

/** One value per variant, each one of that variant's keys. */
export type VariantSelection<V extends VariantMap> = { [K in keyof V]?: keyof V[K] };

type Option<V extends VariantMap> = { [K in keyof V]: V[K][keyof V[K]] }[keyof V];
type Keys<U> = U extends unknown ? keyof U : never;
type ValueAt<U, K extends PropertyKey> = U extends Record<K, infer X> ? X : never;

/** The props `variants()` returns: the base's, plus any a variant value may set, typed as what they may be set to. */
export type VariantProps<B, V extends VariantMap> = { -readonly [K in keyof B]: B[K] | ValueAt<Option<V>, K> } & {
  -readonly [K in Exclude<Keys<Option<V>>, keyof B>]?: ValueAt<Option<V>, K>;
};

/**
 * Maps variant props to primitive props, like `cva` without CSS: `base`, then each variant's chosen value (else its
 * default) merged over it in the order of `variants`. An unknown variant or value is a type error.
 */
export function variants<const B extends object, const V extends VariantMap>(config: {
  base: B;
  variants: V;
  defaults?: VariantSelection<V>;
}): (selection?: VariantSelection<V>) => VariantProps<B, V> {
  return (selection = {}) => {
    const props = { ...config.base };
    const chosen: Record<string, PropertyKey | undefined> = selection;
    const defaults: Record<string, PropertyKey | undefined> = config.defaults ?? {};
    // With neither a choice nor a default, `values["undefined"]` is undefined, which `Object.assign` skips.
    for (const [name, values] of Object.entries(config.variants))
      Object.assign(props, values[String(chosen[name] ?? defaults[name])]);
    return props as VariantProps<B, V>;
  };
}
