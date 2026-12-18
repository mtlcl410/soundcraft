# Windows queue 2026-12-19 (start after 01:30; user's Windows is free then)
First: a short ASIO4ALL In 3 level check on the p5 host (the loop cable is back on Model 12 ch 3). If it's not on ch 3, report and run no ASIO cases.
Use a private target per head and never share targets. Release build, 4-crate tests and workspace clippy -D warnings on each plain head, then WASAPI cases (structural; the WASAPI input is silent), then ASIO4ALL on the -with-1737 heads. Restore p5 and run c25 after ASIO. Report each head as it finishes.

Order, by fork branch / plan file:
1. #1736 wintest/1736-merged-main 381def189 ; ASIO wintest/1736-merged-main-with-1737 de5bd648e ; plan ~/sc-results4/reviews/1736-windows-plan.md
2. #1936 wintest/1936-merged-main 924dbcfec ; ASIO wintest/1936-merged-main-with-1737 108780c9b ; plan reviews/s0lidr0ck/1936-windows-plan.md (incl. C3, a pulse take after the count-off)
3. #1937 wintest/1937-merged-main fdc376ad2 ; ASIO wintest/1937-merged-main-with-1737 9e8a235a0 ; plan reviews/s0lidr0ck/1937-windows-plan.md
4. #1770 wintest/1770-merged-main 37cd30911 and #1939 wintest/1939-merged-main 114fa2fd1 ; ASIO wintest/1939-merged-main-with-1737 fe2119c42 ; plans reviews/s0lidr0ck/1770-windows-plan.md, 1939-windows-plan.md
5. #1768 wintest/1768-merged-main f277f959f and #1784 wintest/1784-merged 97f4c718 ; ASIO wintest/1768-merged-main-with-1737 9b0b65d0b, wintest/1784-merged-with-1737 ebb6a4ea ; plan reviews/s0lidr0ck/1768-windows-plan.md
6. otf: ASIO wintest/main-76c0a0cfd-with-1737 847047198 (A) vs wintest/fix-otf-punch-playhead-with-1737 2d35e73d2 (B) ; click: wintest/click-track-strip-with-1737 049115a82 ; plan pt-compare/issues/otf-punch-one-buffer-early/asio-plan.md
