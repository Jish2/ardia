import { createServer } from "node:http";

const words = "ardia keeps tabs calm while pages load images scripts styles and fonts without losing a single event".split(" ");
const text = (n, seed) => Array.from({ length: n }, (_, i) => words[(i * 7 + seed) % words.length]).join(" ");
const script = (n) => `(()=>{const t=${JSON.stringify(Array.from({ length: 900 }, (_, i) => ({ id: i, name: text(4, i + n) })))};let s=0;for(let r=0;r<40;r++)for(const x of t)s+=x.name.length*r;window.done=(window.done||0)+(s>0);})();`;
const style = (n) => Array.from({ length: 300 }, (_, i) => `.c${n}-${i}{color:hsl(${i} 50% 40%);padding:${i % 9}px;margin:${i % 5}px}`).join("\n");
const image = (n) => `<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90">${Array.from({ length: 60 }, (_, i) => `<circle cx="${(i * 13) % 160}" cy="${(i * 7) % 90}" r="${3 + (i % 9)}" fill="hsl(${(i * n) % 360} 60% 50%)"/>`).join("")}</svg>`;

const heavy = (articles) => `<!doctype html><meta charset="utf-8"><title>Heavy page</title>
${Array.from({ length: 25 }, (_, i) => `<link rel="stylesheet" href="/style/${i}.css">`).join("")}
<h1>News</h1>
${Array.from({ length: articles }, (_, i) => `<article class="c${i % 25}-${i % 300}"><h2>${text(6, i)}</h2>${Array.from({ length: 120 / articles }, (_, k) => `<img loading="eager" width="160" height="90" src="/image/${i + k * articles}.svg">`).join("")}<p>${text(60, i)}</p><ul>${Array.from({ length: 5 }, (_, k) => `<li>${text(5, k + i)}</li>`).join("")}</ul></article>`).join("")}
${Array.from({ length: 50 }, (_, i) => `<script src="/script/${i}.js"></script>`).join("")}
<script>
let n=0;const list=document.querySelector("article ul");const timers=window.timers=new Map();
const every=(name,ms,run)=>timers.set(setInterval(run,ms),name);
addEventListener("load",()=>fetch("/loaded/"+location.pathname.split("/")[2]));
every("list",250,()=>{const li=document.createElement("li");li.textContent="update "+(++n);list.append(li);if(list.children.length>60)list.firstChild.remove()});
every("fetch",120,()=>fetch("/data/"+n).then(r=>r.json()));
</script>`;
const small = (name) => `<!doctype html><title>Page ${name}</title><h1>${name}</h1>`;

export function serve() {
  const served = { count: 0, last: 0, pages: {} };
  const server = createServer((request, response) => {
    served.count++;
    served.last = Date.now();
    const url = new URL(request.url, "http://x");
    const [, kind, name = ""] = url.pathname.split("/");
    if (kind === "heavy") served.pages[name] = { first: Date.now() };
    if (kind === "loaded" && served.pages[name]) served.pages[name].loaded = Date.now();
    const answer = { heavy: ["text/html", () => heavy(Number(url.searchParams.get("articles") ?? 120))], small: ["text/html", () => small(name)], script: ["text/javascript", () => script(parseInt(name, 10))], style: ["text/css", () => style(parseInt(name, 10))], image: ["image/svg+xml", () => image(parseInt(name, 10) + 1)], loaded: ["text/plain", () => ""], data: ["application/json", () => JSON.stringify({ n: name, rows: text(200, 3) })] }[kind];
    if (!answer) return response.writeHead(404).end();
    response.writeHead(200, { "content-type": answer[0], "cache-control": "no-store" }).end(answer[1]());
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done({ server, seen: () => ({ ...served }), at: `http://127.0.0.1:${server.address().port}` })));
}
