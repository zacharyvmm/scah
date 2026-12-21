import { test, expect } from 'bun:test'

import { CompiledQuery, Element, parse, Query, QueryBuilder, QueryFactory, Store } from '../index'

test('Basic selection', () => {
  const html = `
  <div>
    Hello World
    <a href="https://example.com">Example Website</a>
  </div>
  `
  const query = Query.all('div', { innerHtml: true, text: true })
    .all('a', { innerHtml: true, text: true })
    .build()
  const store = parse(html, [query])

  expect(store.length).toBe(2)

  expect(store.get('div')?.length).toBe(1)

  let div = store.get('div')?.at(0)
  expect(div?.toJson()).toEqual({
    name: 'div',
    class: undefined,
    id: undefined,
    attributes: {},
    innerHtml: `
    Hello World
    <a href="https://example.com">Example Website</a>
  `,
    rawText: undefined,
    text: 'Hello World Example Website',
  })

  let a = div?.get('a').at(0)

  expect(a?.toJson()).toEqual({
    name: 'a',
    class: undefined,
    id: undefined,
    attributes: { href: 'https://example.com' },
    innerHtml: `Example Website`,
    rawText: undefined,
    text: 'Example Website',
  })
})

test('Tree selection', () => {
  const html = `
  <section id="products">
    <div class="product">
      <h1>Product #1</h1>
      <img src="https://example.com/p1.png"/>
      <p>
        Hello World for Product #1
      </p>
    </div>
    <div class="product">
      <h1>Product #2</h1>
      <img src="https://example.com/p2.png"/>
      <p>
        Hello World for Product #2
      </p>
    </div>
  </section>
  `
  const query = Query.all('#products', { innerHtml: true, text: true })
    .all('.product', { innerHtml: true, text: true })
    .then((p) => [
      p.all('h1', { innerHtml: true, text: true }),
      p.all('img', { innerHtml: false, text: false }),
      p.all('p', { innerHtml: true, text: true }),
    ])
    .build()
  const store = parse(html, [query])

  expect(store.length).toBe(9)

  const products_section = store.get('#products')
  expect(products_section?.length).toBe(1)

  expect(products_section![0]?.name).toBe('section')
  expect(products_section![0]?.id).toBe('products')

  const products = products_section![0].get('.product')!

  expect(products[0].name).toBe('div')
  expect(products[0].className).toBe('product')

  const product1 = {
    h1: products[0].get('h1')[0],
    img: products[0].get('img')[0],
    p: products[0].get('p')[0],
  }
  expect(product1.h1.name).toBe('h1')
  expect(product1.h1.innerHtml).toBe('Product #1')
  expect(product1.h1.text).toBe('Product #1')

  expect(product1.img.name).toBe('img')
  expect(product1.img.attributes).toEqual({ src: 'https://example.com/p1.png' })

  expect(product1.p.name).toBe('p')
  expect(product1.p.text).toBe('Hello World for Product #1')

  expect(products[1].name).toBe('div')
  expect(products[1].className).toBe('product')

  const product2 = {
    h1: products[1].get('h1')[0],
    img: products[1].get('img')[0],
    p: products[1].get('p')[0],
  }

  expect(product2.h1.name).toBe('h1')
  expect(product2.h1.innerHtml).toBe('Product #2')
  expect(product2.h1.text).toBe('Product #2')

  expect(product2.img.name).toBe('img')
  expect(product2.img.attributes).toEqual({ src: 'https://example.com/p2.png' })

  expect(product2.p.name).toBe('p')
  expect(product2.p.text).toBe('Hello World for Product #2')
})

function generateHtml(count: number): string {
  let html = "<html><body><div id='content'>"

  for (let i = 0; i < count; i++) {
    // Added some entities (&lt;) and bold tags (<b>) to make text extraction work harder
    html += `<div class="article"><a href="/post/${i}"><b>Post</b> &lt;${i}&gt;</a></div>`
  }

  html += '</div></body></html>'
  return html
}
test('find 5_000 anchor tags', () => {
  const html = generateHtml(5000)
  const query = Query.all('a', {
    innerHtml: true,
    text: true,
  }).build()
  const store = parse(html, [query])

  const links = store.get('a')?.map((e) => e.toJson())

  const generated_links = Array.from({ length: 5000 }, (_, i) => ({
    name: 'a',
    id: undefined,
    class: undefined,
    attributes: { href: `/post/${i}` },
    innerHtml: `<b>Post</b> &lt;${i}&gt;`,
    rawText: undefined,
    text: `Post <${i}>`,
  }))

  expect(links).toEqual(generated_links)
})

test('Save defaults missing keys to false', () => {
  const html = `<div><span>Hello</span></div>`
  const query = Query.all('div', { text: true }).all('span', { innerHtml: true }).build()
  const store = parse(html, [query])

  const div = store.get('div')?.at(0)
  expect(div?.innerHtml).toBeNull()
  expect(div?.text).toBe('Hello')

  const span = div?.get('span').at(0)
  expect(span?.innerHtml).toBe('Hello')
  expect(span?.text).toBeNull()
})

test('Save defaults omitted object to false', () => {
  const html = `<div><span>Hello</span></div>`
  const query = Query.all('div').all('span').build()
  const store = parse(html, [query])

  const div = store.get('div')?.at(0)
  expect(div?.innerHtml).toBeNull()
  expect(div?.text).toBeNull()

  const span = div?.get('span').at(0)
  expect(span?.innerHtml).toBeNull()
  expect(span?.text).toBeNull()
})

test('Save can match attributes without retaining them', () => {
  const html = `<a id="hero" class="promoted" href="/post">Post</a>`
  const query = Query.all('a.promoted[href]', { attributes: false }).build()
  const store = parse(html, [query])

  const anchor = store.get('a.promoted[href]')?.at(0)
  expect(anchor?.name).toBe('a')
  expect(anchor?.attributes).toEqual({})
  expect(anchor?.id).toBeNull()
  expect(anchor?.className).toBeNull()
})

test("store remains valid after query object goes out of scope", () => {
  // Query tapes (selector strings) are owned by the query objects.
  // This test verifies that dropping the query does not invalidate
  // the store, because the store keeps its queries alive.
  const store = (() => {
    const q = Query.all("a[href]", { innerHtml: true, text: true }).build()
    return parse("<a href='x'>x</a>", [q])
  })()

  const hits = store.get("a[href]")
  expect(hits).toHaveLength(1)
  expect(hits![0].name).toBe("a")
  expect(hits![0].attributes).toEqual({ href: "x" })
})

test('rawText preserves entities while text decodes them', () => {
  const html = '<p>A&nbsp;&amp;&#x20;B</p>'
  const query = Query.all('p', { rawText: true, text: true }).build()
  const store = parse(html, [query])
  const p = store.get('p')?.at(0)
  expect(p?.rawText).toBe('A&nbsp;&amp;&#x20;B')
  expect(p?.text).toBe('A\u00a0& B')
})

test('requested empty text is empty string not null', () => {
  const html = '<div></div>'
  const query = Query.all('div', { rawText: true, text: true }).build()
  const store = parse(html, [query])
  const div = store.get('div')?.at(0)
  expect(div?.rawText).toBe('')
  expect(div?.text).toBe('')
})

test('save options map rawText and text independently', () => {
  const html = '<p>A&amp;B</p>'

  const rawOnly = parse(html, [Query.all('p', { rawText: true }).build()])
  expect(rawOnly.get('p')?.at(0)?.rawText).toBe('A&amp;B')
  expect(rawOnly.get('p')?.at(0)?.text).toBeNull()

  const textOnly = parse(html, [Query.all('p', { text: true }).build()])
  expect(textOnly.get('p')?.at(0)?.rawText).toBeNull()
  expect(textOnly.get('p')?.at(0)?.text).toBe('A&B')

  const both = parse(html, [Query.all('p', { rawText: true, text: true }).build()])
  expect(both.get('p')?.at(0)?.rawText).toBe('A&amp;B')
  expect(both.get('p')?.at(0)?.text).toBe('A&B')

  const omitted = parse(html, [Query.all('p', {}).build()])
  expect(omitted.get('p')?.at(0)?.rawText).toBeNull()
  expect(omitted.get('p')?.at(0)?.text).toBeNull()
})

test('legacy textContent still requests normalized text', () => {
  const html = '<p>A&nbsp;&amp; B</p>'
  const store = parse(html, [Query.all('p', { textContent: true }).build()])
  const p = store.get('p')?.at(0)

  expect(p?.rawText).toBeNull()
  expect(p?.text).toBe('A\u00a0& B')
  expect(p?.textContent).toBe('A\u00a0& B')
})

test('classes have their public names', () => {
  let factory: QueryFactory | undefined
  const builder: QueryBuilder = Query.all('main').then((f: QueryFactory) => {
    factory = f
    return [f.all('a')]
  })
  const query: CompiledQuery = builder.build()
  const store: Store = parse('<main><a>x</a></main>', [query])
  const elements: Element[] = store.get('main')!

  expect(query).toBeInstanceOf(CompiledQuery)
  expect(query.constructor.name).toBe('CompiledQuery')
  expect(builder).toBeInstanceOf(QueryBuilder)
  expect(factory).toBeInstanceOf(QueryFactory)
  expect(store).toBeInstanceOf(Store)
  expect(elements[0]).toBeInstanceOf(Element)

  const scah = require('../index')
  expect(Object.keys(scah).filter((name) => /^J[sS]/.test(name) && scah[name] !== undefined)).toEqual([])
})

test('save defaults to Save none: name and attributes only', () => {
  const html = '<main><a href="x" id="i" class="c">text</a></main>'
  for (const query of [
    Query.all('a'),
    Query.first('a'),
    Query.all('main').all('a'),
    Query.all('main').first('a'),
    Query.all('main').then((f) => [f.all('a')]),
    Query.all('main').then((f) => [f.first('a')]),
  ]) {
    const store = parse(html, [query.build()])
    let a = store.query(0)![0]
    if (a.name !== 'a') a = a.get('a')[0]
    expect([a.name, a.id, a.className, a.attributes]).toEqual(['a', 'i', 'c', { href: 'x' }])
    expect([a.innerHtml, a.rawText, a.text]).toEqual([null, null, null])
  }
})

test('Save is an options interface, not a runtime helper export', () => {
  const scah = require('../index')
  expect(scah.Save).toBeUndefined()
})

test('queries with the same selector keep separate results', () => {
  const html = '<a href="x">one</a>'
  const store = parse(html, [
    Query.all('a', { innerHtml: false }).build(),
    Query.all('a', { innerHtml: true }).build(),
  ])

  expect(store.query(0)?.map((a) => a.innerHtml)).toEqual([null])
  expect(store.query(1)?.map((a) => a.innerHtml)).toEqual(['one'])
  expect(store.get('a')?.length).toBe(1)
  expect(store.query(2)).toBeNull()
})

test('multi-child then appends all branches', () => {
  const html = `<main><a href="1">one</a><span>s</span><p>p</p></main>`
  const query = Query.all('main', { text: true })
    .then((q) => [q.all('a', { text: true }), q.all('span', { text: true }), q.all('p', { text: true })])
    .build()
  const store = parse(html, [query])
  const main = store.get('main')!.at(0)!
  expect(main.get('a')[0].text).toBe('one')
  expect(main.get('span')[0].text).toBe('s')
  expect(main.get('p')[0].text).toBe('p')
})

test('build can be reused without consuming the builder', () => {
  const builder = Query.all('a', { text: true })
  const q1 = builder.build()
  const q2 = builder.build()
  const store1 = parse('<a>1</a>', [q1])
  const store2 = parse('<a>2</a>', [q2])
  expect(store1.get('a')![0].text).toBe('1')
  expect(store2.get('a')![0].text).toBe('2')
})

test('builder methods return the builder they were called on', () => {
  const builder = Query.all('main')
  expect(builder.all('a')).toBe(builder)
  expect(builder.first('b')).toBe(builder)
  expect(builder.then((q) => [q.all('c')])).toBe(builder)
})

test('a builder kept from a chain shares later calls', () => {
  const html = '<x><y><z>1</z></y></x>'
  const a = Query.all('x')
  const b = a.all('y')
  a.first('z', { text: true })

  const y = parse(html, [b.build()]).get('x')![0].get('y')[0]
  expect(y.get('z').map((z) => z.text)).toEqual(['1'])
})

test('chained calls nest each selector under the last', () => {
  const html = '<x><y><z>1</z></y><z>2</z></x>'
  const query = Query.all('x').all('y').first('z', { text: true }).build()

  const y = parse(html, [query]).get('x')![0].get('y')[0]
  expect(y.get('z').map((z) => z.text)).toEqual(['1'])
})

test('then copies a child builder as it is when the callback returns', () => {
  const html = '<div id="a"><div id="b"><div id="c"></div></div></div>'
  const builder = Query.all('div')
  builder.then(() => [builder])

  const divs = parse(html, [builder.build()]).get('div')!
  expect(divs.map((div) => div.id)).toEqual(['a', 'b', 'c'])
  expect(divs[0].get('div').map((div) => div.id)).toEqual(['b', 'c'])
})

test('then accepts a chained child and calls on its own builder', () => {
  const html = '<main><span><a><b>1</b></a></span><a><b>2</b></a></main>'
  const builder = Query.all('main')
  builder.then((q) => {
    builder.all('span')
    return [q.all('a').all('b', { text: true })]
  })

  const span = parse(html, [builder.build()]).get('main')![0].get('span')[0]
  expect(
    span
      .get('a')[0]
      .get('b')
      .map((b) => b.text),
  ).toEqual(['1'])
})

test('save getters can re-enter the same builder through a chain alias', () => {
  for (const method of ['all', 'first'] as const) {
    const builder = Query.all('main')
    const alias = builder.all('section')
    const html = '<main><section><a>link</a></section></main>'
    const result = builder[method]('a', {
      get text() {
        expect(parse(html, [alias.build()]).length).toBe(2)
        return true
      },
    })
    expect(result).toBe(alias)
    const section = parse(html, [builder.build()]).get('main')![0].get('section')[0]
    expect(section.get('a')[0].text).toBe('link')
  }
})

test('then can build and extend a chain alias before attaching its children', () => {
  const builder = Query.all('main')
  const alias = builder.all('section')
  const html = '<main><section><a><b></b></a></section></main>'
  expect(
    builder.then((factory) => {
      expect(parse(html, [alias.build()]).length).toBe(2)
      alias.then((inner) => [inner.all('a')])
      return [factory.all('b')]
    }),
  ).toBe(alias)
  const section = parse(html, [builder.build()]).get('main')![0].get('section')[0]
  expect(section.get('a')[0].get('b')).toHaveLength(1)
})

test('then rejects a callback result that is not an array of builders', () => {
  const callbacks = [
    (q: QueryFactory) => [q],
    () => [{}],
    () => [1],
    () => [Query.all('a').build()],
    () => [Object.create(QueryBuilder.prototype)],
  ]
  for (const callback of callbacks) {
    const typed = callback as unknown as (q: QueryFactory) => QueryBuilder[]
    expect(() => Query.all('main').then(typed)).toThrow('a `then` callback must return an array of QueryBuilder')
  }
  const notArray = (() => null) as unknown as (q: QueryFactory) => QueryBuilder[]
  expect(() => Query.all('main').then(notArray)).toThrow()
})

test('one query can be shared by several parses', () => {
  const q = Query.all('a', { text: true }).build()
  const stores = ['<a>1</a>', '<a>2</a>', '<a>3</a>'].map((html) => parse(html, [q]))
  expect(stores.map((s) => s.get('a')![0].text)).toEqual(['1', '2', '3'])
})

test('element remains valid after store is dropped', () => {
  const element = (() => {
    const q = Query.all('a', { text: true }).build()
    const store = parse('<a href="x">hi</a>', [q])
    return store.get('a')![0]
  })()
  Bun.gc(true)
  expect(element.name).toBe('a')
  expect(element.text).toBe('hi')
  expect(element.getAttribute('href')).toBe('x')
})

test('nested element remains valid after parent list is dropped', () => {
  const child = (() => {
    const q = Query.all('div', { text: true }).all('a', { text: true }).build()
    const store = parse('<div><a href="nested">n</a></div>', [q])
    const parents = store.get('div')!
    return parents[0]!.get('a')[0]!
  })()
  Bun.gc(true)
  expect(child.name).toBe('a')
  expect(child.getAttribute('href')).toBe('nested')
  expect(child.text).toBe('n')
})

test('JsonElement typing is exported', () => {
  const q = Query.all('a', { text: true }).build()
  const store = parse('<a id="x" class="c">hi</a>', [q])
  const json = store.get('a')![0]!.toJson()
  const typed: import('../index').JsonElement = json
  expect(typed.name).toBe('a')
  expect(typed.id).toBe('x')
  expect(typed.class).toBe('c')
  expect(typed.text).toBe('hi')
  expect(typed.attributes).toEqual({})
})

test('selective lookup cardinality', () => {
  const html =
    '<s1>x</s1>' +
    Array.from({ length: 10 }, () => '<s10>x</s10>').join('') +
    Array.from({ length: 100 }, () => '<a>x</a>').join('')
  const store = parse(html, [
    Query.all('s1', { text: true }).build(),
    Query.all('s10', { text: true }).build(),
    Query.all('a', { text: true }).build(),
  ])
  expect(store.get('s1')).toHaveLength(1)
  expect(store.get('s10')).toHaveLength(10)
  expect(store.get('a')).toHaveLength(100)
  expect(store.get('missing')).toBeNull()
})

test('a query without matches returns an empty array', () => {
  const store = parse('<div>no links</div>', [Query.all('a[href]').build()])
  expect(store.get('a[href]')).toEqual([])
  expect(store.query(0)).toEqual([])
  expect(store.get('a')).toBeNull()
  expect(store.query(1)).toBeNull()
})

test('a child query without matches returns an empty array', () => {
  const q = Query.all('article')
    .then((a) => [a.all('h2', { text: true })])
    .build()
  const store = parse('<article><h2>A</h2></article><article>no heading</article>', [q])
  const headings = store.get('article')?.map((a) => a.get('h2').map((h) => h.text))
  expect(headings).toEqual([['A'], []])
  expect(() => store.get('article')?.at(1)?.get('p')).toThrow(/`p` is not a child query/)
})

test('parse with empty queries throws', () => {
  expect(() => parse('<a></a>', [])).toThrow(/parse requires at least one query/)
})

test('invalid selector fails at build', () => {
  expect(() => Query.all('').build()).toThrow()
  expect(() => Query.all('a[').build()).toThrow()
})

test('nested sibling combinators on the scope fail at build', () => {
  const nestedError = /nested queries only match inside their parent match/
  for (const selector of [':scope + p', ':scope ~ p', '+ p', '~ p', ':scope + p, h2']) {
    expect(() => Query.all('h1').all(selector).build()).toThrow(nestedError)
    expect(() =>
      Query.all('h1')
        .then((h1) => [h1.all(selector)])
        .build(),
    ).toThrow(nestedError)
  }
  expect(() => Query.all('+ p').build()).toThrow(/requires a preceding selector/)
})

test('selector errors count bytes from the start of the selector', () => {
  const cases: [string, number][] = [
    ['+ p', 0],
    ['  + p', 2],
    ['h2, + p', 4],
    ['h2,   + p', 6],
    ['h2, a[', 6],
  ]
  for (const [selector, position] of cases) {
    expect(() => Query.all(selector).build()).toThrow(new RegExp(` at byte ${position}$`))
  }
})

test('nested sibling combinators after the scope still match', () => {
  const html = '<section><h2>a</h2><p>one</p><div><h2>b</h2><p>two</p></div><p>three</p></section>'
  const cases: [string, string[]][] = [
    [':scope > h2 + p', ['one']],
    ['> h2 ~ p', ['one', 'three']],
    [':scope h2 ~ p', ['one', 'two', 'three']],
  ]
  for (const [selector, expected] of cases) {
    const query = Query.all('section')
      .then((section) => [section.all(selector, { text: true })])
      .build()
    const section = parse(html, [query]).get('section')![0]
    expect(section.get(selector).map((p) => p.text)).toEqual(expected)
  }
})

test('attributes preserve missing versus empty values', () => {
  const q = Query.all('input', { innerHtml: true, text: true }).build()
  const store = parse('<input disabled value="">', [q])
  const element = store.get('input')![0]
  for (const attributes of [element.attributes, element.toJson().attributes]) {
    expect(attributes.disabled).toBeNull()
    expect(attributes.value).toBe('')
    expect(attributes.placeholder).toBeUndefined()
  }
  expect(element.getAttribute('value')).toBe('')
  expect(element.getAttribute('missing')).toBeNull()
})

test('attribute values are decoded', () => {
  const html = '<p id="&#x61;" class="x&#32;y" title="&amp;" lang="a&#x62;" data-q="?a=1&copy=2">x</p>'
  const count = (selector: string) =>
    parse(html, [Query.all(selector, {}).build()]).get(selector)?.length ?? 0

  // What jsdom gives.
  expect(count('[title="&"]')).toBe(1)
  expect(count('[title="&amp;"]')).toBe(0)
  expect(count('[lang=ab]')).toBe(1)
  expect(count('#a.x.y')).toBe(1)

  const element = parse(html, [Query.all('p', {}).build()]).get('p')![0]
  expect(element.id).toBe('a')
  expect(element.className).toBe('x y')
  expect(element.getAttribute('title')).toBe('&')
  expect(element.attributes).toEqual({ title: '&', lang: 'ab', 'data-q': '?a=1&copy=2' })
})

test('attribute values normalize newlines and NUL', () => {
  // A CR from a reference (`&#13;`) stays CR; one written in the HTML is LF.
  const html = '<p id="i\0" class="x\r\ny" title="a\r\nb" lang="x\0y" dir="c\rd" data-r="&#13;\r">t</p>'
  const count = (selector: string) =>
    parse(html, [Query.all(selector, {}).build()]).get(selector)?.length ?? 0

  // What a browser's getAttribute gives.
  expect(count('[lang="x\uFFFDy"]')).toBe(1)
  expect(count('[title="a\nb"]')).toBe(1)
  expect(count('p.x.y')).toBe(1)

  const element = parse(html, [Query.all('p', {}).build()]).get('p')![0]
  expect(element.id).toBe('i\uFFFD')
  expect(element.className).toBe('x\ny')
  expect(element.getAttribute('title')).toBe('a\nb')
  expect(element.attributes).toEqual({ title: 'a\nb', lang: 'x\uFFFDy', dir: 'c\nd', 'data-r': '\r\n' })
})

test('attributes materialize zero to many', () => {
  const q = Query.all('el', { innerHtml: true, text: true }).build()
  const attrs = (n: number) => Array.from({ length: n }, (_, i) => `k${i}="v${i}"`).join(' ')
  const expected = (n: number) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`k${i}`, `v${i}`]))

  for (const n of [0, 1, 8, 9, 24]) {
    expect(parse(`<el ${attrs(n)}></el>`, [q]).get('el')![0].attributes).toEqual(expected(n))
  }
})

test('large result collection correctness', () => {
  const count = 10_000
  let html = ''
  for (let i = 0; i < count; i++) {
    html += `<a href="/${i}">x</a>`
  }
  const q = Query.all('a', { text: true }).build()
  const store = parse(html, [q])
  const hits = store.get('a')
  expect(hits).toHaveLength(count)
  expect(hits![0].getAttribute('href')).toBe('/0')
  expect(hits![count - 1].getAttribute('href')).toBe(`/${count - 1}`)
})
