"""Extract links from Common Crawl in batches with scah and Polars.

From crates/bindings/scah-python, run
    uv run --extra polars --with warcio,w3lib examples/common_crawl.py
    uv run --extra polars --with warcio,w3lib,pyarrow examples/common_crawl.py --all --output links.parquet
"""

import argparse
from contextlib import nullcontext
from itertools import islice
from pathlib import Path
from urllib.request import urlopen

import scah
from w3lib.encoding import html_to_unicode
from warcio.archiveiterator import ArchiveIterator

import polars as pl

# First entry in crawl-data/CC-MAIN-2025-51/warc.paths.gz.
WARC_URL = (
    "https://data.commoncrawl.org/crawl-data/CC-MAIN-2025-51/"
    "segments/1764871306713.64/warc/CC-MAIN-20251204191828-20251204221828-00000.warc.gz"
)


def html_pages(stream):
    """Yield the original URL and HTML body of each successful page response."""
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
        _, html = html_to_unicode(content_type, record.content_stream().read())
        yield record.rec_headers.get_header("WARC-Target-URI"), html


def scrape(rows, batch_size: int, output: Path | None):
    # Reuse the same expression for every batch.
    query = scah.Query.all("a[href]", scah.Save.only_text()).build()
    matches = scah.polars.parse("html", query, attributes=["href"]).alias("links")
    preview = pl.DataFrame(
        schema={"url": pl.String, "text": pl.String, "href": pl.String}
    )
    page_count = link_count = 0

    if output:
        from pyarrow.parquet import ParquetWriter

        sink = ParquetWriter(output, preview.to_arrow().schema)
    else:
        sink = nullcontext()

    with sink as writer:
        while True:
            pages = pl.DataFrame(
                islice(rows, batch_size),
                schema={"url": pl.String, "html": pl.String},
                orient="row",
            )
            if pages.is_empty():
                break
            links = (
                pages.select("url", matches)
                .explode("links")
                .drop_nulls("links")
                .unnest("links")
                .select("url", "text", "href")
            )
            page_count += pages.height
            link_count += links.height
            if preview.height < 10:
                preview.extend(links.head(10 - preview.height))
            if writer is not None and not links.is_empty():
                writer.write_table(links.to_arrow())
            del pages, links  # Release this batch before reading the next one.

    print(f"Found {link_count} links across {page_count} pages")
    print(preview)


def main():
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

    source = args.warc.open("rb") if args.warc else urlopen(WARC_URL, timeout=30)
    with source as stream:
        scrape(islice(html_pages(stream), args.limit), args.batch_size, args.output)


if __name__ == "__main__":
    main()
