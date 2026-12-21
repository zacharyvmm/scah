// tsc --strict --noEmit --skipLibCheck __test__/attributes.types.ts
import type { Element, JsonElement } from '../index'

declare const element: Element
declare const json: JsonElement

// @ts-expect-error An absent attribute is undefined, even with strict null checks.
const live: string | null = element.attributes.placeholder
// @ts-expect-error The plain object also omits missing attributes.
const saved: string | null = json.attributes.placeholder

export { live, saved }
