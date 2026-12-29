/**
 * fraqon-dl —— 把 R2 bucket 里的安装包/更新包暴露成 HTTP 直链。
 *
 * 为什么要有这一层：官网（Cloudflare Pages 的 fraqon.pages.dev）只放文案和截图，
 * 二进制一律不进 Pages —— 站内直发未公证 .dmg 会被 Google 安全浏览整站标记。
 * R2 的 r2.dev 公共域名有速率限制、不推荐生产使用，所以外面再套一个 Worker：
 *   https://fraqon-dl.fraqon.workers.dev/<key>
 * 域名到位后把 routes 打开即可换成 https://dl.<domain>/<key>，链接形态一致。
 *
 * 目录约定（bucket: fraqon-dl）：
 *   Fraqon-<ver>-arm64.dmg
 *   Fraqon-<ver>-arm64.zip
 *   Fraqon-<ver>-arm64.zip.sig
 *   updates/stable/latest.json    ← 自动更新清单
 *   releases.json                 ← 官网读取的发布索引（可选）
 */

const CACHE_IMMUTABLE = "public, max-age=31536000, immutable";
const CACHE_MANIFEST = "public, max-age=60";

function json(data, status = 200, cache = CACHE_MANIFEST) {
  return new Response(JSON.stringify(data, null, 2) + "\n", {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": cache,
      "access-control-allow-origin": "*",
    },
  });
}

/** 从 Range 头里取出 {offset, length}，不合法则返回 null（按整文件返回） */
function parseRange(header, size) {
  if (!header) return null;
  const m = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!m) return null;
  const [, rawStart, rawEnd] = m;
  if (rawStart === "" && rawEnd === "") return null;
  let start;
  let end;
  if (rawStart === "") {
    // bytes=-N：最后 N 字节
    const n = Number(rawEnd);
    if (!Number.isFinite(n) || n <= 0) return null;
    start = Math.max(0, size - n);
    end = size - 1;
  } else {
    start = Number(rawStart);
    end = rawEnd === "" ? size - 1 : Number(rawEnd);
    if (!Number.isFinite(start) || !Number.isFinite(end)) return null;
    if (start > end) return null;
    end = Math.min(end, size - 1);
  }
  if (start >= size) return null;
  return { start, end, length: end - start + 1 };
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);

    if (request.method === "OPTIONS") {
      return new Response(null, {
        status: 204,
        headers: {
          "access-control-allow-origin": "*",
          "access-control-allow-methods": "GET, HEAD, OPTIONS",
          "access-control-allow-headers": "range",
          "access-control-max-age": "86400",
        },
      });
    }

    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response("Method not allowed", { status: 405 });
    }

    const key = decodeURIComponent(url.pathname.replace(/^\/+/, ""));

    // 健康检查：部署后 curl 一下就知道 R2 binding 通不通
    if (key === "healthz") {
      const probe = await env.BUCKET.head("__healthz__");
      return json({ ok: true, bucket: env.BUCKET ? "bound" : "missing", probe: probe ? "hit" : "miss" });
    }

    // 根路径给人看的说明，同时列出当前版本（读 releases.json，缺失就返回空）
    if (!key) {
      let releases = null;
      try {
        const manifest = await env.BUCKET.get("releases.json");
        if (manifest) releases = JSON.parse(await manifest.text());
      } catch (err) {
        releases = null;
      }
      return json({ app: "Fraqon", note: "二进制下载站，仅 GET/HEAD", releases });
    }

    // 挡住路径穿越与乱猜
    if (key.includes("..")) {
      return new Response("Bad request", { status: 400 });
    }

    const isManifest = key.endsWith(".json");
    const headers = new Headers();

    const parsed = request.headers.get("range");
    // 先 HEAD 拿大小，Range 请求才需要；普通下载直接 get 流式返回
    let object;
    if (parsed) {
      const head = await env.BUCKET.head(key);
      if (!head) return new Response("Not found", { status: 404 });
      const size = head.size;
      const range = parseRange(parsed, size);
      if (!range) {
        headers.set("content-range", `bytes */${size}`);
        return new Response("Range not satisfiable", { status: 416, headers });
      }
      object = await env.BUCKET.get(key, { range: { offset: range.start, length: range.length } });
      if (!object) return new Response("Not found", { status: 404 });
      headers.set("content-range", `bytes ${range.start}-${range.end}/${size}`);
      headers.set("content-length", String(range.length));
      headers.set("accept-ranges", "bytes");
      headers.set("content-type", isManifest ? "application/json; charset=utf-8" : "application/octet-stream");
      headers.set("cache-control", isManifest ? CACHE_MANIFEST : CACHE_IMMUTABLE);
      headers.set("access-control-allow-origin", "*");
      headers.set("access-control-expose-headers", "content-length, content-range, etag");
      if (request.method === "HEAD") return new Response(null, { status: 206, headers });
      return new Response(object.body, { status: 206, headers });
    }

    object = await env.BUCKET.get(key);
    if (!object) {
      return new Response(`Not found: ${key}\n`, {
        status: 404,
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }

    headers.set("etag", object.httpEtag);
    headers.set("accept-ranges", "bytes");
    headers.set("access-control-allow-origin", "*");
    headers.set("access-control-expose-headers", "content-length, content-range, etag");

    if (isManifest) {
      headers.set("content-type", "application/json; charset=utf-8");
      headers.set("cache-control", CACHE_MANIFEST);
    } else {
      headers.set("content-type", "application/octet-stream");
      // 带版本号的文件名内容不可变，可以长期缓存
      headers.set("cache-control", CACHE_IMMUTABLE);
      headers.set(
        "content-disposition",
        `attachment; filename="${key.split("/").pop()}"`
      );
    }

    if (request.method === "HEAD") {
      headers.set("content-length", String(object.size));
      return new Response(null, { status: 200, headers });
    }
    return new Response(object.body, { headers });
  },
};
