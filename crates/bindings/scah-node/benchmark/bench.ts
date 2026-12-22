import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'

import * as cheerio from 'cheerio'
import { Window as HappyWindow } from 'happy-dom'
import { JSDOM } from 'jsdom'
import { parseHTML as linkedomParse } from 'linkedom'
import { bench, do_not_optimize, group, run } from 'mitata'
import { parse as nhpParse } from 'node-html-parser'

import { Query, parse } from '../index.js'

type ScenarioName = 'simple-all' | 'simple-first' | 'whatwg-all-links' | 'nested-all'

type CliOptions = {
  jsonOutput?: string
  scenario?: ScenarioName
  library?: string
  checkOnly: boolean
}

type Snapshot = {
  innerHtml: string | null
  text: string | null
}

type LinkSnapshot = Snapshot & { href: string | null | undefined }

type ProductSnapshot = Snapshot & {
  title: Snapshot
  rating: Snapshot
  description: Snapshot
}

/**
 * One way per library to parse a document and read what it selects: the `href`, inner HTML, and text of links,
 * and the inner HTML and text of product cards and their fields.
 */
type Scraper = {
  all: (html: string, tag: string) => LinkSnapshot[]
  first: (html: string, tag: string) => LinkSnapshot
  nested: (html: string) => ProductSnapshot[]
}

type MitataRun = {
  name: string
  error?: unknown
  stats?: {
    avg: number
    samples: number[]
  }
}

type MitataBenchmark = {
  alias: string
  runs: MitataRun[]
}

const QUERY = 'a'
const ELEMENTS = 10_000
const BENCHMARK_NAME = 'node-parse-query'
const DEFAULT_JSON_OUTPUT = './benchmark/results/synthetic.json'
const SPEC_HTML_FILE = resolve('../../../benches/bench_data/html.spec.whatwg.org.html')
/** Links in the pinned specification; `matches` in benches/comparison.json. */
const SPEC_LINKS = 66_853
const SAVE = { innerHtml: true, text: true }

type DomElement = {
  innerHTML: string
  textContent: string | null
  getAttribute: (name: string) => string | null | undefined
  querySelector: (selector: string) => unknown
}

type DomRoot = {
  querySelector: (selector: string) => unknown
  querySelectorAll: (selector: string) => Iterable<unknown>
}

function readDom(node: unknown): Snapshot {
  const element = node as DomElement
  return { innerHtml: element.innerHTML, text: element.textContent }
}

function readDomLink(node: unknown): LinkSnapshot {
  return { href: (node as DomElement).getAttribute('href'), ...readDom(node) }
}

/** Libraries whose documents answer `querySelector` like a browser's. */
function domScraper(parseDocument: (html: string) => unknown): Scraper {
  const open = (html: string) => parseDocument(html) as DomRoot
  return {
    all: (html, tag) => Array.from(open(html).querySelectorAll(tag), readDomLink),
    first: (html, tag) => readDomLink(open(html).querySelector(tag)),
    nested: (html) =>
      Array.from(open(html).querySelectorAll('.product'), (product) => ({
        ...readDom(product),
        title: readDom((product as DomElement).querySelector('h1')),
        rating: readDom((product as DomElement).querySelector('.rating')),
        description: readDom((product as DomElement).querySelector('.description')),
      })),
  }
}

type ScahElement = ReturnType<ReturnType<typeof parse>['get']>[number]

function readScah(element: ScahElement): Snapshot {
  return { innerHtml: element.innerHtml, text: element.text }
}

function readScahLink(element: ScahElement): LinkSnapshot {
  return { href: element.getAttribute('href'), ...readScah(element) }
}

const scahScraper: Scraper = {
  all: (html, tag) =>
    parse(html, [Query.all(tag, SAVE).build()])
      .get(tag)
      .map(readScahLink),
  first: (html, tag) => readScahLink(parse(html, [Query.first(tag, SAVE).build()]).get(tag)[0]),
  nested: (html) => {
    const query = Query.all('.product', SAVE)
      .then((product) => [
        product.first('> h1', SAVE),
        product.first('> .rating', SAVE),
        product.first('> .description', SAVE),
      ])
      .build()
    return parse(html, [query])
      .get('.product')
      .map((product) => ({
        ...readScah(product),
        title: readScah(product.get('> h1')[0]),
        rating: readScah(product.get('> .rating')[0]),
        description: readScah(product.get('> .description')[0]),
      }))
  },
}

function readCheerio(element: cheerio.Cheerio<any>): Snapshot {
  return { innerHtml: element.html(), text: element.text() }
}

function readCheerioLink(element: cheerio.Cheerio<any>): LinkSnapshot {
  return { href: element.attr('href'), ...readCheerio(element) }
}

const cheerioScraper: Scraper = {
  all: (html, tag) => {
    const $ = cheerio.load(html)
    return $(tag)
      .toArray()
      .map((element) => readCheerioLink($(element)))
  },
  first: (html, tag) => readCheerioLink(cheerio.load(html)(tag).first()),
  nested: (html) => {
    const $ = cheerio.load(html)
    return $('.product')
      .toArray()
      .map((product) => {
        const node = $(product)
        return {
          ...readCheerio(node),
          title: readCheerio(node.children('h1').first()),
          rating: readCheerio(node.children('.rating').first()),
          description: readCheerio(node.children('.description').first()),
        }
      })
  },
}

/** Keep happy-dom from fetching the stylesheets and scripts a page links to; jsdom doesn't by default. */
const HAPPY_DOM_OFFLINE = {
  settings: {
    disableCSSFileLoading: true,
    disableJavaScriptFileLoading: true,
    handleDisabledFileLoadingAsSuccess: true,
  },
}

/** happy-dom needs its window closed, and finds elements by tag name here: its `querySelectorAll` throws on Bun. */
function withHappyDom<T>(html: string, read: (document: HappyWindow['document']) => T): T {
  const window = new HappyWindow(HAPPY_DOM_OFFLINE)
  try {
    window.document.write(html)
    return read(window.document)
  } finally {
    window.close()
  }
}

const happyDomScraper: Omit<Scraper, 'nested'> = {
  all: (html, tag) =>
    withHappyDom(html, (document) => Array.from(document.getElementsByTagName(tag), (element) => readDomLink(element))),
  first: (html, tag) => withHappyDom(html, (document) => readDomLink(document.getElementsByTagName(tag).item(0))),
}

const SCRAPERS: Record<string, Omit<Scraper, 'nested'> & Partial<Scraper>> = {
  scah: scahScraper,
  cheerio: cheerioScraper,
  jsdom: domScraper((html) => new JSDOM(html).window.document),
  'node-html-parser': domScraper((html) => nhpParse(html)),
  linkedom: domScraper((html) => linkedomParse(html).document),
  'happy-dom': happyDomScraper,
}

/** Left out of the WHATWG scenario; benches/comparison.json gives the reasons. */
const WHATWG_OMITTED = new Set(['node-html-parser', 'jsdom', 'happy-dom'])

function generateHtml(count: number): string {
  let html = "<html><body><div id='content'>"

  for (let i = 0; i < count; i++) {
    html += `<div class="article"><a href="/post/${i}"><b>Post</b> &lt;${i}&gt;</a></div>`
  }

  html += '</div></body></html>'
  return html
}

function generateProductCatalogHtml(count: number): string {
  let html = '<html><body><section id="products">'

  for (let i = 1; i <= count; i++) {
    const rating = ((i - 1) % 5) + 1
    html += `<div class="product"><h1>Product #${i}</h1><span class="rating">${rating}/5</span><p class="description">Description</p></div>`
  }

  html += '</section></body></html>'
  return html
}

function parseCliArgs(argv: string[]): CliOptions {
  const options: CliOptions = { checkOnly: false }

  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index]

    if (arg === '--json') {
      const next = argv[index + 1]
      if (next && !next.startsWith('--')) {
        options.jsonOutput = next
        index++
      } else {
        options.jsonOutput = DEFAULT_JSON_OUTPUT
      }
    }

    if (arg === '--scenario') {
      const next = argv[index + 1] as ScenarioName | undefined
      if (next) {
        options.scenario = next
        index++
      }
    }

    // Measure one library in this process.
    if (arg === '--library') {
      options.library = argv[++index]
    }

    // Run every library once and check what it finds, without measuring.
    if (arg === '--check') {
      options.checkOnly = true
    }
  }

  return options
}

type PytestBenchmark = {
  group: string
  name: string
  fullname: string
  stats: { mean: number; rounds: number; data: number[] }
}

/** The shape pytest-benchmark writes, in seconds, which benches/report/report.py imports. */
function toPytestBenchmarks(benchmarks: MitataBenchmark[]): PytestBenchmark[] {
  return benchmarks.flatMap((benchmark) =>
    benchmark.runs.map((run) => {
      if (run.error || !run.stats) {
        throw new Error(`${run.name} failed in ${benchmark.alias}`, { cause: run.error })
      }
      return {
        group: benchmark.alias,
        name: run.name,
        fullname: `${benchmark.alias}::${run.name}`,
        stats: {
          mean: run.stats.avg / 1_000_000_000,
          rounds: run.stats.samples.length,
          data: run.stats.samples.map((nanoseconds) => nanoseconds / 1_000_000_000),
        },
      }
    }),
  )
}

function writeJsonOutput(outputPath: string, benchmarks: PytestBenchmark[]) {
  const absolutePath = resolve(outputPath)
  const output = { machine_info: { runtime: 'bun' }, bench_name: BENCHMARK_NAME, benchmarks }
  mkdirSync(dirname(absolutePath), { recursive: true })
  writeFileSync(absolutePath, JSON.stringify(output, null, 2))
  console.log(`Benchmark JSON saved to ${absolutePath}`)
}

function expectEqual(what: string, found: unknown, expected: unknown) {
  if (found !== expected) {
    throw new Error(`${what}: found ${found}, expected ${expected}`)
  }
}

/** Fail before measuring if a library finds or reads something other than what was asked for. */
function checkSnapshot(what: string, snapshot: Snapshot, innerHtml: string, text: string) {
  expectEqual(`${what} inner HTML`, snapshot.innerHtml, innerHtml)
  // scah separates blocks and collapses whitespace like a browser's `innerText`; the others return `textContent`.
  const withoutWhitespace = (value: string | null) => value?.replace(/\s+/g, '')
  expectEqual(`${what} text`, withoutWhitespace(snapshot.text), withoutWhitespace(text))
}

type Scenario = {
  title: string
  libraries: string[]
  /** Check what the library finds, then return the function to time. */
  prepare: (library: string) => () => unknown
}

function simpleAll(library: string) {
  const { all } = SCRAPERS[library]
  const html = generateHtml(ELEMENTS)
  const links = all(html, QUERY)
  const last = ELEMENTS - 1
  expectEqual(`${library} simple-all`, links.length, ELEMENTS)
  expectEqual(`${library} simple-all href`, links[last].href, `/post/${last}`)
  checkSnapshot(`${library} simple-all`, links[last], `<b>Post</b> &lt;${last}&gt;`, `Post <${last}>`)
  return () => all(html, QUERY)
}

function simpleFirst(library: string) {
  const { first } = SCRAPERS[library]
  const html = generateHtml(ELEMENTS)
  const link = first(html, QUERY)
  expectEqual(`${library} simple-first href`, link.href, '/post/0')
  checkSnapshot(`${library} simple-first`, link, '<b>Post</b> &lt;0&gt;', 'Post <0>')
  return () => first(html, QUERY)
}

function whatwgAllLinks(library: string) {
  const { all } = SCRAPERS[library]
  const html = readFileSync(SPEC_HTML_FILE, 'utf8')
  expectEqual(`${library} whatwg-all-links`, all(html, QUERY).length, SPEC_LINKS)
  return () => all(html, QUERY)
}

function nestedAll(library: string) {
  const nested = SCRAPERS[library].nested!
  const html = generateProductCatalogHtml(ELEMENTS)
  const products = nested(html)
  expectEqual(`${library} nested-all`, products.length, ELEMENTS)
  const last = products[ELEMENTS - 1]
  const title = `Product #${ELEMENTS}`
  checkSnapshot(
    `${library} nested-all product`,
    last,
    `<h1>${title}</h1><span class="rating">5/5</span><p class="description">Description</p>`,
    `${title}5/5Description`,
  )
  checkSnapshot(`${library} nested-all title`, last.title, title, title)
  checkSnapshot(`${library} nested-all rating`, last.rating, '5/5', '5/5')
  checkSnapshot(`${library} nested-all description`, last.description, 'Description', 'Description')
  return () => nested(html)
}

const LIBRARIES = Object.keys(SCRAPERS)

const SCENARIOS: Record<ScenarioName, Scenario> = {
  'simple-all': { title: 'Simple Selection', libraries: LIBRARIES, prepare: simpleAll },
  'simple-first': { title: 'Simple First Selection', libraries: LIBRARIES, prepare: simpleFirst },
  'whatwg-all-links': {
    title: 'WHATWG All Links',
    libraries: LIBRARIES.filter((library) => !WHATWG_OMITTED.has(library)),
    prepare: whatwgAllLinks,
  },
  'nested-all': {
    title: 'Synthetic Nested Query',
    libraries: LIBRARIES.filter((library) => SCRAPERS[library].nested),
    prepare: nestedAll,
  },
}

/** Check and time one library, or only check it. */
async function runLibrary(name: ScenarioName, library: string) {
  const { title, prepare } = SCENARIOS[name]
  const scrape = prepare(library)
  if (options.checkOnly) {
    console.log(`checked ${name}: ${library}`)
    return
  }
  group(title, () => {
    bench(library, () => do_not_optimize(scrape()))
  })
  const result = await run(options.jsonOutput ? { format: 'quiet' } : {})
  if (options.jsonOutput) {
    writeJsonOutput(options.jsonOutput, toPytestBenchmarks(result.benchmarks as MitataBenchmark[]))
  }
}

/** Give each library its own process, so that one's garbage and heap size don't slow the next. */
function runEachLibrary(scenarios: ScenarioName[]) {
  const directory = mkdtempSync(join(tmpdir(), 'scah-bench-'))
  const partialOutput = join(directory, 'library.json')
  const benchmarks: PytestBenchmark[] = []
  try {
    for (const name of scenarios) {
      for (const library of SCENARIOS[name].libraries) {
        const args = [process.argv[1], '--scenario', name, '--library', library]
        if (options.checkOnly) {
          args.push('--check')
        } else if (options.jsonOutput) {
          args.push('--json', partialOutput)
        }
        const { status } = spawnSync(process.execPath, args, { stdio: 'inherit' })
        if (status !== 0) {
          throw new Error(`${library} failed in ${name}`)
        }
        if (options.jsonOutput && !options.checkOnly) {
          benchmarks.push(...JSON.parse(readFileSync(partialOutput, 'utf8')).benchmarks)
        }
      }
    }
  } finally {
    rmSync(directory, { recursive: true })
  }
  if (options.jsonOutput && !options.checkOnly) {
    writeJsonOutput(options.jsonOutput, benchmarks)
  }
}

const options = parseCliArgs(process.argv.slice(2))
if (options.scenario && !(options.scenario in SCENARIOS)) {
  throw new Error(`unknown scenario ${options.scenario}`)
}

if (options.scenario && options.library) {
  await runLibrary(options.scenario, options.library)
} else if (options.scenario) {
  runEachLibrary([options.scenario])
} else {
  const scenarios = Object.keys(SCENARIOS) as ScenarioName[]
  const hasSpec = existsSync(SPEC_HTML_FILE)
  if (!hasSpec) {
    console.warn(`Skipping WHATWG benchmark: missing ${SPEC_HTML_FILE}; run: just download-html-spec-bench`)
  }
  runEachLibrary(scenarios.filter((name) => hasSpec || name !== 'whatwg-all-links'))
}
