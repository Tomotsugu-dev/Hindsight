// 把 docs/features/<lang>/*.md 渲染成静态 HTML，输出到 web/docs/。
// 搜索索引由随后的 pagefind 生成（见 package.json 的 build:docs）。
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import GithubSlugger from "github-slugger";
import MarkdownIt from "markdown-it";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SRC = path.join(ROOT, "docs/features");
const OUT = path.join(ROOT, "web/docs");

// dir: 源目录名；slug: 站点 URL 段（与 landing 页目录一致）；landing: 该语言官网首页
// 简中首页带 ?hl=zh，和首页语言菜单一样，免得浏览器不是中文的人被根路径跳走
const LANGS = [
  { dir: "zh", slug: "zh", html: "zh-CN", name: "简体中文", docs: "功能", landing: "/?hl=zh" },
  { dir: "zh-TW", slug: "tw", html: "zh-TW", name: "繁體中文", docs: "功能", landing: "/tw/" },
  { dir: "en", slug: "en", html: "en", name: "English", docs: "Features", landing: "/en/" },
  { dir: "ja", slug: "ja", html: "ja", name: "日本語", docs: "機能", landing: "/ja/" },
  { dir: "es", slug: "es", html: "es", name: "Español", docs: "Funciones", landing: "/en/" },
  { dir: "pt-BR", slug: "pt", html: "pt-BR", name: "Português", docs: "Recursos", landing: "/pt/" },
];

// 顶栏和页脚的文字，和各语言首页一字不差；es 没有首页，照 pt 的说法译。nav 的键是首页各节的 id
const UI = {
  zh: {
    nav: { features: "功能", demo: "演示", download: "下载" },
    navLabel: "页面", language: "语言", darkMode: "深色模式",
    releases: "所有版本", changelog: "更新日志", guide: "功能说明",
    repo: "GitHub 仓库", issues: "报告问题", themes: "主题市场",
  },
  tw: {
    nav: { features: "功能", demo: "示範", download: "下載" },
    navLabel: "頁面", language: "語言", darkMode: "深色模式",
    releases: "所有版本", changelog: "更新紀錄", guide: "功能說明",
    repo: "GitHub 儲存庫", issues: "回報問題", themes: "主題市集",
  },
  en: {
    nav: { features: "Features", demo: "Demo", download: "Download" },
    navLabel: "Page", language: "Language", darkMode: "Dark mode",
    releases: "All releases", changelog: "Changelog", guide: "Features",
    repo: "GitHub repository", issues: "Report a problem", themes: "Theme market",
  },
  ja: {
    nav: { features: "機能", demo: "デモ", download: "ダウンロード" },
    navLabel: "ページ", language: "言語", darkMode: "ダークモード",
    releases: "すべてのバージョン", changelog: "更新履歴", guide: "機能説明",
    repo: "GitHub リポジトリ", issues: "問題を報告", themes: "テーママーケット",
  },
  es: {
    nav: { features: "Funciones", demo: "Demo", download: "Descargar" },
    navLabel: "Página", language: "Idioma", darkMode: "Modo oscuro",
    releases: "Todas las versiones", changelog: "Novedades", guide: "Funciones",
    repo: "Repositorio en GitHub", issues: "Informar de un problema", themes: "Tienda de temas",
  },
  pt: {
    nav: { features: "Recursos", demo: "Demo", download: "Download" },
    navLabel: "Página", language: "Idioma", darkMode: "Modo escuro",
    releases: "Todas as versões", changelog: "Novidades", guide: "Recursos",
    repo: "Repositório no GitHub", issues: "Relatar um problema", themes: "Loja de temas",
  },
};

const GITHUB = "https://github.com/Tomotsugu-dev/Backglance";

const escapeHtml = (s) =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

function createMarkdown() {
  const md = new MarkdownIt({ html: true });
  // 标题 id 与 GitHub 的锚点算法一致，文档里写给 GitHub 的 #锚点 链接无需改动
  md.core.ruler.push("heading_ids", (state) => {
    const slugger = new GithubSlugger();
    const tokens = state.tokens;
    tokens.forEach((token, i) => {
      if (token.type !== "heading_open") return;
      const text = tokens[i + 1].children
        .filter((t) => t.type === "text" || t.type === "code_inline")
        .map((t) => t.content)
        .join("");
      token.attrSet("id", slugger.slug(text));
    });
  });
  // 窄屏放不下的表格在自己的框里横向滚动，不把页面撑宽
  md.renderer.rules.table_open = () => '<div class="doc-table">\n<table>\n';
  md.renderer.rules.table_close = () => "</table>\n</div>\n";
  return md;
}

// 页面顺序以 README 目录表里的出现顺序为准
function pageOrder(readme) {
  return [...readme.matchAll(/\]\(\.\/([a-z-]+)\.md\)/g)].map((m) => m[1]);
}

function pageTitle(md, source, isIndex) {
  if (isIndex) {
    const m = source.match(/<h1[^>]*>(.*?)<\/h1>/s);
    return m[1].trim();
  }
  const tokens = md.parse(source, {});
  const i = tokens.findIndex((t) => t.type === "heading_open" && t.tag === "h1");
  return tokens[i + 1].content;
}

// 页内目录：h2–h4，id 已由 heading_ids 规则写好
function headings(tokens) {
  return tokens.flatMap((t, i) =>
    t.type === "heading_open" && ["h2", "h3", "h4"].includes(t.tag)
      ? [{
          level: Number(t.tag[1]),
          id: t.attrGet("id"),
          text: tokens[i + 1].children
            .filter((c) => c.type === "text" || c.type === "code_inline")
            .map((c) => c.content)
            .join(""),
        }]
      : [],
  );
}

// 正文开头写给 GitHub 看的目录（第一个 h2 之前、链接全是本页锚点的列表）：
// 网站桌面端左栏已有同样的目录，加个 class 让 CSS 藏掉
function markInlineToc(tokens) {
  const h2 = tokens.findIndex((t) => t.type === "heading_open" && t.tag === "h2");
  const start = tokens.findIndex((t, i) => t.type === "bullet_list_open" && t.level === 0 && (h2 < 0 || i < h2));
  if (start < 0) return;
  const end = tokens.findIndex((t, i) => i > start && t.type === "bullet_list_close" && t.level === 0);
  const links = tokens
    .slice(start, end)
    .flatMap((t) => t.children ?? [])
    .filter((c) => c.type === "link_open");
  if (links.length && links.every((l) => l.attrGet("href").startsWith("#"))) {
    tokens[start].attrJoin("class", "doc-inline-toc");
  }
}

function rewriteLinks(html, slug) {
  return html
    .replace(/(href=")\.\/([a-z-]+)\.md(#[^"]*)?"/g, (_, h, page, hash = "") => `${h}/docs/${slug}/${page}/${hash}"`)
    .replace(/(src=")\.\/imgs\//g, `$1/docs/${slug}/imgs/`)
    .replace(/src="(?:\.\.\/)+src\/assets\/logo\.png"/g, 'src="/docs/assets/logo.png"')
    .replace(/<img /g, '<img loading="lazy" ');
}

function renderPage({ lang, key, title, body, toc, pages, isIndex, keysOf }) {
  const ui = UI[lang.slug];
  const url = (k) => `/docs/${lang.slug}/${k ? `${k}/` : ""}`;
  // 当前页下面挂它的小节；只有一个小节时不挂
  const tocList = toc.length > 1
    ? `\n        <ul class="doc-toc">\n          ${toc
        .map((h) => `<li class="toc-h${h.level}"><a href="#${escapeHtml(h.id)}">${escapeHtml(h.text)}</a></li>`)
        .join("\n          ")}\n        </ul>`
    : "";
  const side = [{ key: "", title: pages.index }, ...pages.list]
    .map((p) =>
      p.key === key
        ? `<a href="${url(p.key)}" aria-current="page">${escapeHtml(p.title)}</a>${tocList}`
        : `<a href="${url(p.key)}">${escapeHtml(p.title)}</a>`,
    )
    .join("\n        ");
  // 那种语言没有这一页时去它的目录页
  const langItems = LANGS.map((l) => {
    const href = `/docs/${l.slug}/${key && keysOf.get(l.slug).has(key) ? `${key}/` : ""}`;
    return l === lang
      ? `<li><a href="${href}" aria-current="page">${l.name}</a></li>`
      : `<li><a href="${href}" hreflang="${l.html}">${l.name}</a></li>`;
  }).join("\n          ");
  const navLinks = Object.entries(ui.nav)
    .map(([id, label]) => `<a href="${lang.landing}#${id}">${label}</a>`)
    .join("\n        ");
  return `<!DOCTYPE html>
<html lang="${lang.html}">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>${escapeHtml(title.replace(/<[^>]+>/g, ""))} · Backglance ${lang.docs}</title>
  <link rel="icon" type="image/png" href="/docs/assets/logo.png">
  <script src="/color-mode.js"></script>
  <link rel="stylesheet" href="/docs/pagefind/pagefind-ui.css">
  <link rel="stylesheet" href="/site.css">
  <link rel="stylesheet" href="/docs/docs.css?v=6">
</head>
<body>
  <header class="topline">
    <div class="page topline-inner">
      <a href="${lang.landing}" class="brand">
        <img src="/docs/assets/logo.png" alt="" width="28" height="28">
        <span>Backglance</span>
      </a>
      <nav class="topline-links" aria-label="${ui.navLabel}">
        ${navLinks}
      </nav>
      <details class="lang">
        <summary aria-label="${ui.language}">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="12" cy="12" r="10"></circle>
            <path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"></path>
            <line x1="2" y1="12" x2="22" y2="12"></line>
          </svg>
          ${lang.name}
        </summary>
        <ul>
          ${langItems}
        </ul>
      </details>
      <button type="button" class="mode-toggle" aria-label="${ui.darkMode}" aria-pressed="false">
        <svg class="icon-moon" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"></path>
        </svg>
        <svg class="icon-sun" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="12" cy="12" r="4"></circle>
          <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"></path>
        </svg>
      </button>
      <a href="${GITHUB}" class="topline-github" aria-label="GitHub">
        <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.92.58.1.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.87-1.54-3.87-1.54-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.55-.29-5.23-1.28-5.23-5.69 0-1.26.45-2.29 1.19-3.1-.12-.29-.52-1.47.11-3.05 0 0 .97-.31 3.18 1.18a11.05 11.05 0 0 1 5.79 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.58.23 2.76.12 3.05.74.81 1.18 1.84 1.18 3.1 0 4.42-2.69 5.4-5.25 5.68.41.36.78 1.06.78 2.14 0 1.55-.01 2.79-.01 3.17 0 .31.21.67.8.55C20.21 21.39 23.5 17.08 23.5 12 23.5 5.65 18.35.5 12 .5z"/>
        </svg>
      </a>
    </div>
  </header>

  <div class="page doc-layout">
    <aside class="doc-side">
      <div id="search" class="doc-search"></div>
      <nav class="doc-pages" aria-label="${lang.docs}">
        ${side}
      </nav>
    </aside>
    <main class="doc-main">
      <article class="doc-body"${isIndex ? "" : " data-pagefind-body"}>
${body}
      </article>
    </main>
  </div>

  <footer class="foot">
    <div class="page foot-grid">
      <div class="foot-brand">
        <p class="foot-name">Backglance</p>
        <p>© 2026 Backglance contributors · GPL 3.0</p>
      </div>
      <ul>
        <li><a href="${GITHUB}/releases">${ui.releases}</a></li>
        <li><a href="${GITHUB}/tree/main/docs/release-notes">${ui.changelog}</a></li>
        <li><a href="${url("")}">${ui.guide}</a></li>
      </ul>
      <ul>
        <li><a href="${GITHUB}">${ui.repo}</a></li>
        <li><a href="${GITHUB}/issues">${ui.issues}</a></li>
        <li><a href="/themes/?lang=${lang.html}">${ui.themes}</a></li>
      </ul>
    </div>
  </footer>

  <script src="/docs/pagefind/pagefind-ui.js"></script>
  <script>
    new PagefindUI({ element: "#search", baseUrl: "/docs/", showImages: false, showSubResults: true });

    // 页内目录：高亮正在读的小节，并让左栏跟着滚到它
    (function () {
      var links = document.querySelectorAll(".doc-toc a");
      if (!links.length) return;
      var side = document.querySelector(".doc-pages");
      var heads = Array.prototype.map.call(links, function (a) {
        return document.getElementById(decodeURIComponent(a.hash.slice(1)));
      });
      var current = null;
      var pending = false;
      function update() {
        pending = false;
        var i = 0;
        for (var k = 0; k < heads.length; k++) {
          if (heads[k].getBoundingClientRect().top <= 100) i = k;
        }
        // 到底时最后几个短小节到不了顶部，直接算最后一个
        if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2) i = heads.length - 1;
        if (links[i] === current) return;
        if (current) current.classList.remove("active");
        current = links[i];
        current.classList.add("active");
        var r = current.getBoundingClientRect();
        var s = side.getBoundingClientRect();
        if (r.top < s.top || r.bottom > s.bottom) side.scrollTop += r.top - s.top - s.height / 2;
      }
      window.addEventListener("scroll", function () {
        if (!pending) {
          pending = true;
          requestAnimationFrame(update);
        }
      }, { passive: true });
      update();
    })();

    // 窄屏左栏是一行横着滑的标签，把当前页滑到中间
    (function () {
      var pages = document.querySelector(".doc-pages");
      var here = pages.querySelector("a[aria-current]");
      if (pages.scrollWidth > pages.clientWidth) {
        pages.scrollLeft = here.offsetLeft - (pages.clientWidth - here.offsetWidth) / 2;
      }
    })();
  </script>
</body>
</html>
`;
}

// 站点根 /docs/：按浏览器语言跳到对应语言
function renderRoot() {
  const links = LANGS.map((l) => `<li><a href="/docs/${l.slug}/">${l.name}</a></li>`).join("");
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Backglance Features</title>
  <link rel="icon" type="image/png" href="/docs/assets/logo.png">
  <script>
    (function () {
      var lang = (navigator.language || "en").toLowerCase();
      var slug = "en";
      if (lang.indexOf("zh") === 0) slug = /^zh-?(tw|hk|mo|hant)/.test(lang) ? "tw" : "zh";
      else if (lang.indexOf("ja") === 0) slug = "ja";
      else if (lang.indexOf("es") === 0) slug = "es";
      else if (lang.indexOf("pt") === 0) slug = "pt";
      location.replace("/docs/" + slug + "/");
    })();
  </script>
</head>
<body><ul>${links}</ul></body>
</html>
`;
}

function build() {
  rmSync(OUT, { recursive: true, force: true });
  mkdirSync(path.join(OUT, "assets"), { recursive: true });
  cpSync(path.join(ROOT, "src/assets/logo.png"), path.join(OUT, "assets/logo.png"));
  cpSync(path.join(import.meta.dirname, "docs.css"), path.join(OUT, "docs.css"));
  writeFileSync(path.join(OUT, "index.html"), renderRoot());

  const md = createMarkdown();
  // 先读完所有语言，语言菜单要知道别的语言有没有同一页
  const sites = LANGS.map((lang) => {
    const dir = path.join(SRC, lang.dir);
    const read = (name) => readFileSync(path.join(dir, `${name}.md`), "utf8");
    const readme = read("README");
    const keys = pageOrder(readme);
    const sources = Object.fromEntries(keys.map((k) => [k, read(k)]));
    const pages = {
      index: pageTitle(md, readme, true),
      list: keys.map((k) => ({ key: k, title: pageTitle(md, sources[k], false) })),
    };
    return { lang, dir, readme, keys, sources, pages };
  });
  const keysOf = new Map(sites.map((s) => [s.lang.slug, new Set(s.keys)]));

  const written = []; // { file, slug, html }
  for (const { lang, dir, readme, keys, sources, pages } of sites) {
    const emit = (key, source, isIndex) => {
      const title = isIndex ? pages.index : pages.list.find((p) => p.key === key).title;
      const tokens = md.parse(source, {});
      markInlineToc(tokens);
      const body = rewriteLinks(md.renderer.render(tokens, md.options, {}), lang.slug);
      const html = renderPage({ lang, key, title, body, toc: headings(tokens), pages, isIndex, keysOf });
      const file = path.join(OUT, lang.slug, key, "index.html");
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, html);
      written.push({ file, slug: lang.slug, key, html });
    };
    emit("", readme, true);
    keys.forEach((k) => emit(k, sources[k], false));
    cpSync(path.join(dir, "imgs"), path.join(OUT, lang.slug, "imgs"), { recursive: true });
  }
  checkLinks(written);
  console.log(`文档站已生成：${written.length} 个页面 → ${path.relative(ROOT, OUT)}`);
}

// 构建期校验：站内页面、锚点、图片必须都存在
function checkLinks(written) {
  const ids = new Map(written.map((w) => [`/docs/${w.slug}/${w.key ? `${w.key}/` : ""}`, new Set([...w.html.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]))]));
  const errors = [];
  for (const w of written) {
    const self = `/docs/${w.slug}/${w.key ? `${w.key}/` : ""}`;
    for (const [, href] of w.html.matchAll(/href="([^"]+)"/g)) {
      if (!/^(#|\/docs\/(zh|tw|en|ja|es|pt)\/)/.test(href)) continue;
      const [pagePart, hash] = href.split("#");
      const target = pagePart || self;
      if (!ids.has(target)) {
        errors.push(`${self}: 页面不存在 ${href}`);
      } else if (hash && !ids.get(target).has(decodeURIComponent(hash))) {
        errors.push(`${self}: 锚点不存在 ${href}`);
      }
    }
    for (const [, src] of w.html.matchAll(/src="(\/docs\/[^"]+\.png)"/g)) {
      if (!existsSync(path.join(ROOT, "web", src))) errors.push(`${self}: 图片不存在 ${src}`);
    }
  }
  if (errors.length) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
}

build();
