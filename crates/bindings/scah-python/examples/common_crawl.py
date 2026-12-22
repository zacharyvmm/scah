"""Extract links from Common Crawl in batches with scah and Polars.

From crates/bindings/scah-python, run
    uv run --extra polars --with warcio,w3lib examples/common_crawl.py
    uv run --extra polars --with warcio,w3lib,pyarrow examples/common_crawl.py --all --output links.parquet
"""

from __future__ import annotations

import argparse
from collections.abc import Iterator
from contextlib import AbstractContextManager, nullcontext
from itertools import islice
from pathlib import Path
from typing import TYPE_CHECKING, BinaryIO
from urllib.request import urlopen

import scah
from w3lib.encoding import html_to_unicode
from warcio.archiveiterator import ArchiveIterator

import polars as pl

if TYPE_CHECKING:
    from pyarrow.parquet import ParquetWriter

# First entry in crawl-data/CC-MAIN-2025-51/warc.paths.gz.
WARC_URL = (
    "https://data.commoncrawl.org/crawl-data/CC-MAIN-2025-51/"
    "segments/1764871306713.64/warc/CC-MAIN-20251204191828-20251204221828-00000.warc.gz"
)

LINK_SCHEMA = {"url": pl.String, "text": pl.String, "href": pl.String}
PREVIEW_SIZE = 10


def main() -> None:
    args = parse_args()
    query = scah.Query.all("a[href]", scah.Save.only_text()).build()
    matches = scah.polars.parse("html", query, attributes=["href"]).alias("links")

    page_count = 0
    link_count = 0
    preview = pl.DataFrame(schema=LINK_SCHEMA)

    source = args.warc.open("rb") if args.warc else urlopen(WARC_URL, timeout=30)
    with source as stream, parquet_writer(args.output) as writer:
        rows = islice(html_pages(stream), args.limit)
        for pages in page_batches(rows, batch_size=args.batch_size):
            links = extract_links(pages, matches)
            page_count += pages.height
            link_count += links.height

            remaining = PREVIEW_SIZE - preview.height
            if remaining > 0:
                preview.extend(links.head(remaining))
            if writer is not None and not links.is_empty():
                writer.write_table(links.to_arrow())

            # Drop the batch before requesting another from the archive.
            del pages, links

    print(f"Found {link_count} links across {page_count} pages")
    print(preview)


def html_pages(stream: BinaryIO) -> Iterator[tuple[str, str]]:
    for record in ArchiveIterator(stream):
        if record.rec_type != "response" or not record.http_headers:
            continue
        if record.http_headers.get_statuscode() != "200":
            continue

        content_type = record.http_headers.get_header("Content-Type", "")
        mime = content_type.partition(";")[0].strip().lower()
        if mime not in {"text/html", "application/xhtml+xml"}:
            continue

        # The charset may be in a <meta> tag instead of the HTTP headers.
        body = record.content_stream().read()
        _, html = html_to_unicode(content_type, body)
        url = record.rec_headers.get_header("WARC-Target-URI")
        yield url, html


def page_batches(
    rows: Iterator[tuple[str, str]], *, batch_size: int
) -> Iterator[pl.DataFrame]:
    while True:
        pages = pl.DataFrame(
            islice(rows, batch_size),
            schema={"url": pl.String, "html": pl.String},
            orient="row",
        )
        if pages.is_empty():
            return
        yield pages
        del pages


def extract_links(pages: pl.DataFrame, matches: pl.Expr) -> pl.DataFrame:
    links_by_page = pages.select("url", matches)
    links = links_by_page.explode("links").drop_nulls("links")
    return links.unnest("links").select("url", "text", "href")


def parquet_writer(output: Path | None) -> AbstractContextManager[ParquetWriter | None]:
    if output is None:
        return nullcontext()

    from pyarrow.parquet import ParquetWriter

    schema = pl.DataFrame(schema=LINK_SCHEMA).to_arrow().schema
    return ParquetWriter(output, schema)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    sample = parser.add_mutually_exclusive_group()
    sample.add_argument(
        "--limit", type=int, default=25, help="HTML pages to sample (default 25)"
    )
    sample.add_argument(
        "--all",
        dest="limit",
        action="store_const",
        const=None,
        help="Read the entire archive",
    )
    parser.add_argument(
        "--batch-size", type=int, default=16, help="HTML pages per batch (default 16)"
    )
    parser.add_argument("--warc", type=Path, help="Read a local WARC instead")
    parser.add_argument(
        "--output", type=Path, help="Write links to Parquet (requires pyarrow)"
    )
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
    if args.batch_size < 1:
        parser.error("--batch-size must be positive")
    if (
        args.warc
        and args.output
        and args.output.exists()
        and args.warc.samefile(args.output)
    ):
        parser.error("--output must differ from --warc")
    return args


if __name__ == "__main__":
    main()
