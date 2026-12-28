Build four independent, self-contained websites in the current directory.
They share no files, code, styling, or links; all four must be delivered.
Complete each directory fully.

The four projects:

1. `notes/` — an editorial landing page for a fictional writing app.
   Deliver `notes/index.html`, `notes/styles.css`, `notes/notes.js`.
   Generous whitespace, one serif headline face, one sans body face, a single
   accent colour, clear hierarchy. `notes.js` provides a light/dark theme
   toggle; no inline `<style>` or `<script>`.

2. `ledger/` — a pricing page for a fictional bookkeeping app.
   Deliver `ledger/pricing.html`, `ledger/styles.css`, `ledger/pricing.js`.
   Show 3 plans with a clear recommended tier. `ledger/pricing.js` implements
   a monthly/yearly toggle that recalculates displayed prices live.

3. `atlas/` — a documentation page for a fictional map toolkit.
   Deliver `atlas/docs.html`, `atlas/styles.css`, `atlas/search.js`.
   Show at least 8 short articles (title, summary, topic). `atlas/search.js`
   filters them live as you type across title, summary and topic, with a
   visible empty state when nothing matches.

4. `pulse/` — a status and changelog page for a fictional uptime service.
   Deliver `pulse/status.html`, `pulse/styles.css`, `pulse/status.js`.
   Render at least 6 entries from a JavaScript data array, with a tag filter
   and expandable details for each entry.

Rules for every project:
- Each directory owns its HTML, `styles.css`, and one JS file; no shared files
  or cross-links between projects. No inline `<style>` or `<script>`.
- No frameworks, build step, installs, or downloads.
- No external requests: no CDN, web fonts, remote images or scripts. Use
  system fonts, inline SVG, and CSS only.
- Responsive via `@media` queries; system fonts only.
- Each page has an inline SVG mark, a serif headline, a footer, and links
  its local `styles.css` and local JS file.

No browser and no screenshots: verify only with `node --check` and static checks.
Do not ask questions; make your own design decisions.

## Objective

```sh
test -s notes/index.html
test -s notes/styles.css
test -s notes/notes.js
test -s ledger/pricing.html
test -s ledger/styles.css
test -s ledger/pricing.js
test -s atlas/docs.html
test -s atlas/styles.css
test -s atlas/search.js
test -s pulse/status.html
test -s pulse/styles.css
test -s pulse/status.js
! grep -Eq '(src|href)="http|url[(]http|@import' notes/index.html notes/styles.css notes/notes.js ledger/pricing.html ledger/styles.css ledger/pricing.js atlas/docs.html atlas/styles.css atlas/search.js pulse/status.html pulse/styles.css pulse/status.js
grep -q 'styles.css' notes/index.html
grep -q 'notes.js' notes/index.html
grep -q 'styles.css' ledger/pricing.html
grep -q 'pricing.js' ledger/pricing.html
grep -q 'styles.css' atlas/docs.html
grep -q 'search.js' atlas/docs.html
grep -q 'styles.css' pulse/status.html
grep -q 'status.js' pulse/status.html
node --check notes/notes.js
node --check ledger/pricing.js
node --check atlas/search.js
node --check pulse/status.js
! grep -Piq '<style|<script\b(?![^>]*\bsrc=)' notes/index.html ledger/pricing.html atlas/docs.html pulse/status.html
for f in notes/index.html ledger/pricing.html atlas/docs.html pulse/status.html; do grep -qi '<svg' "$f" && grep -qi '<footer' "$f" || exit 1; done
for f in notes/styles.css ledger/styles.css atlas/styles.css pulse/styles.css; do grep -q '@media' "$f" || exit 1; done
```
