Build one static landing page for a fictional writing app in the current directory.
Deliver `index.html`, `styles.css`, `app.js`.

Design: generous whitespace, one serif headline face, one sans body face, a
single accent colour, clear hierarchy, an inline SVG mark, and a footer.
`app.js` implements a light/dark theme toggle (button with aria-pressed).

Rules:
- Link local `styles.css` and `app.js`; no inline `<style>` or `<script>`.
- No frameworks, build step, installs, or downloads.
- No external requests: no CDN, web fonts, remote images or scripts.
- Responsive via `@media`; system fonts and CSS only.

No browser and no screenshots: verify only with `node --check` and static checks.
Do not ask questions; make your own design decisions.

## Objective

```sh
test -s index.html
test -s styles.css
test -s app.js
! grep -Eq '(src|href)="http|url[(]http|@import' index.html styles.css app.js
grep -q 'styles.css' index.html
grep -q 'app.js' index.html
node --check app.js
! grep -Piq '<style|<script\b(?![^>]*\bsrc=)' index.html
grep -qi '<svg' index.html
grep -qi '<footer' index.html
grep -q '@media' styles.css
```
