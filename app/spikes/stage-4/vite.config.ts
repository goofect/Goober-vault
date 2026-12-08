// Stage 4 spike server: the app's Vite config plus one dev-only endpoint the harness
// posts its results to (written to ./results/). Never part of the app build.
import { defineConfig, mergeConfig, type Plugin } from "vite";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import app from "../../vite.config.ts";

const here = dirname(fileURLToPath(import.meta.url));

function results(): Plugin {
  return {
    name: "stage4-spike-results",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use("/__spike/results", (req, res) => {
        const name = new URL(req.url ?? "", "http://x").searchParams.get("name") ?? "unknown";
        let body = "";
        req.on("data", (chunk) => (body += chunk));
        req.on("end", () => {
          mkdirSync(join(here, "results"), { recursive: true });
          const safe = name.replace(/[^a-z0-9_-]/gi, "_");
          writeFileSync(join(here, "results", `${safe}.json`), body);
          res.statusCode = 204;
          res.end();
        });
      });
    },
  };
}

export default mergeConfig(app, defineConfig({ plugins: [results()] }));
