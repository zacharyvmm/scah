"""One way per library to parse a document and read what it selects.

`all` and `first` read the `href`, the inner HTML, and the text of each link. `nested` reads
the inner HTML and the text of every product card and its title, rating, and description.
"""

from html import escape

import lxml.html
from bs4 import BeautifulSoup
from gazpacho import Soup as GazpachoSoup
from lxml.cssselect import CSSSelector
from parsel import Selector
from selectolax.lexbor import LexborHTMLParser
from selectolax.parser import HTMLParser as ModestHTMLParser

import scah

CHILDREN = ("h1", ".rating", ".description")


class Scah:
    @staticmethod
    def read(element):
        return element.inner_html, element.text

    def read_link(self, element):
        return element.get_attribute("href"), *self.read(element)

    def all(self, html, tag):
        store = scah.parse(html, [scah.Query.all(tag, scah.Save.all()).build()])
        return [self.read_link(element) for element in store.get(tag)]

    def first(self, html, tag):
        store = scah.parse(html, [scah.Query.first(tag, scah.Save.all()).build()])
        return [self.read_link(element) for element in store.get(tag)]

    def nested(self, html):
        children = [f"> {child}" for child in CHILDREN]
        query = (
            scah.Query.all(".product", scah.Save.all())
            .then(lambda product: [product.first(child, scah.Save.all()) for child in children])
            .build()
        )
        return [
            (self.read(product), *(self.read(product.get(child)[0]) for child in children))
            for product in scah.parse(html, [query]).get(".product")
        ]


class BS4:
    @staticmethod
    def read(element):
        return element.decode_contents(), element.get_text()

    def read_link(self, element):
        return element.get("href"), *self.read(element)

    def all(self, html, tag):
        return [self.read_link(element) for element in BeautifulSoup(html, "lxml").find_all(tag)]

    def first(self, html, tag):
        return [self.read_link(BeautifulSoup(html, "lxml").find(tag))]

    def nested(self, html):
        return [
            (self.read(product), *(self.read(product.select_one(child)) for child in CHILDREN))
            for product in BeautifulSoup(html, "lxml").select(".product")
        ]


class Lxml:
    @staticmethod
    def read(element):
        # lxml only serializes whole elements, so inner HTML is the text plus each child.
        children = (lxml.html.tostring(child, encoding="unicode") for child in element)
        inner_html = escape(element.text or "", quote=False) + "".join(children)
        return inner_html, element.text_content()

    def read_link(self, element):
        return element.get("href"), *self.read(element)

    def all(self, html, tag):
        return [self.read_link(element) for element in lxml.html.fromstring(html).cssselect(tag)]

    def first(self, html, tag):
        return [self.read_link(lxml.html.fromstring(html).cssselect(tag)[0])]

    def nested(self, html):
        # `element.cssselect()` translates its selector on every call, which would take
        # most of the time here, so compile each selector once per document.
        select_products = CSSSelector(".product")
        select_children = [CSSSelector(child) for child in CHILDREN]
        return [
            (self.read(product), *(self.read(select(product)[0]) for select in select_children))
            for product in select_products(lxml.html.fromstring(html))
        ]


class Selectolax:
    def __init__(self, parser):
        self.parser = parser

    def read(self, element):
        # The Modest backend has no inner HTML, so it reads the outer HTML.
        html = element.inner_html if self.parser is LexborHTMLParser else element.html
        return html, element.text()

    def read_link(self, element):
        return element.attributes.get("href"), *self.read(element)

    def all(self, html, tag):
        return [self.read_link(element) for element in self.parser(html).css(tag)]

    def first(self, html, tag):
        return [self.read_link(self.parser(html).css_first(tag))]

    def nested(self, html):
        return [
            (self.read(product), *(self.read(product.css_first(child)) for child in CHILDREN))
            for product in self.parser(html).css(".product")
        ]


class Parsel:
    @staticmethod
    def read(element):
        inner_html = "".join(element.xpath("node()").getall())
        return inner_html, element.xpath("string()").get()

    def read_link(self, element):
        return element.attrib.get("href"), *self.read(element)

    def all(self, html, tag):
        return [self.read_link(element) for element in Selector(text=html).css(tag)]

    def first(self, html, tag):
        return [self.read_link(Selector(text=html).css(tag)[0])]

    def nested(self, html):
        return [
            (self.read(product), *(self.read(product.css(child)[0]) for child in CHILDREN))
            for product in Selector(text=html).css(".product")
        ]


class Gazpacho:
    """Finds elements by tag name only, so it has no nested scenario."""

    @staticmethod
    def read_link(element):
        # gazpacho has no inner HTML either, and its `text` skips text inside children.
        return element.attrs.get("href"), element.html, element.text

    def all(self, html, tag):
        return [self.read_link(element) for element in GazpachoSoup(html).find(tag, mode="all")]

    def first(self, html, tag):
        return [self.read_link(GazpachoSoup(html).find(tag, mode="first"))]


SCRAPERS = {
    "Scah": Scah(),
    "lxml": Lxml(),
    "BS4 (lxml)": BS4(),
    "Selectolax (Lexbor)": Selectolax(LexborHTMLParser),
    "Selectolax (Modest)": Selectolax(ModestHTMLParser),
    "Parsel": Parsel(),
    "Gazpacho": Gazpacho(),
}
NESTED_SCRAPERS = {name: scraper for name, scraper in SCRAPERS.items() if hasattr(scraper, "nested")}
