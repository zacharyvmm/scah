package io.github.zacharyvmm.scah.bench;

import java.util.concurrent.TimeUnit;
import org.openjdk.jmh.annotations.Benchmark;
import org.openjdk.jmh.annotations.BenchmarkMode;
import org.openjdk.jmh.annotations.Fork;
import org.openjdk.jmh.annotations.Measurement;
import org.openjdk.jmh.annotations.Mode;
import org.openjdk.jmh.annotations.OutputTimeUnit;
import org.openjdk.jmh.annotations.Param;
import org.openjdk.jmh.annotations.Scope;
import org.openjdk.jmh.annotations.Setup;
import org.openjdk.jmh.annotations.State;
import org.openjdk.jmh.annotations.Warmup;
import org.openjdk.jmh.infra.Blackhole;

/**
 * Read every link of the WHATWG HTML specification. HtmlCleaner is left out: it keeps only
 * 4,033 of the 66,853 links, so its time would not be for the same work.
 */
@State(Scope.Benchmark)
@BenchmarkMode(Mode.AverageTime)
@OutputTimeUnit(TimeUnit.MILLISECONDS)
@Warmup(iterations = 5, time = 1)
@Measurement(iterations = 10, time = 1)
@Fork(2)
public class SpecBenchmark {
    @Param({
        "scah",
        "scah (JNI)",
        "jsoup",
        "jsoup (StreamParser)",
        "Jodd Jerry",
        "Jericho",
    })
    public String library;

    private Scraper scraper;
    private String html;

    @Setup
    public void setUp() {
        scraper = ScrapeBenchmark.checkedScraper(library);
        html = Inputs.spec();
        int found = scraper.all(html, "a", ScrapeBenchmark.blackhole());
        ScrapeBenchmark.expect(library, "whatwg-all-links", found, Inputs.SPEC_LINKS);
    }

    @Benchmark
    public int whatwgAllLinks(Blackhole bh) {
        return scraper.all(html, "a", bh);
    }
}
