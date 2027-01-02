"""Files that JavaScript frameworks open by themselves, taken from the plugins of knip (ISC).

entries.py <checkout of github.com/webpro-nl/knip>  >  crates/sci-dead/src/entries.tsv
One line per pattern: the package that turns it on, the pattern below its folder.
Only what is written as plain text in a plugin is taken: patterns that a plugin
computes are few and are added by hand in OWN.
"""
import re
import sys
from pathlib import Path

OWN = {
    "next": ["{,src/}{instrumentation,instrumentation-client,middleware,proxy}.{js,jsx,ts,tsx}", "{,src/}app/**/{default,error,forbidden,global-error,global-not-found,icon,apple-icon,layout,loading,manifest,not-found,opengraph-image,page,robots,route,sitemap,template,twitter-image,unauthorized}.{js,jsx,ts,tsx}", "{,src/}pages/**/*.{js,jsx,ts,tsx}"],
    "nuxt": ["{,app/}{pages,layouts,middleware,plugins,composables,utils,components}/**/*.{vue,js,jsx,ts,tsx}", "{server,modules,layers}/**/*.{js,ts}"],
    "expo-router": ["{,src/}app/**/*.{js,jsx,ts,tsx}"],
    "@sveltejs/kit": ["src/routes/**/+*.{js,ts}", "src/hooks.{client,server,js,ts}*", "src/params/*.{js,ts}", "src/service-worker.{js,ts}"],
    "plasmo": ["{,src/}{background,content,devtools,newtab,options,popup,sidepanel}.{js,jsx,ts,tsx}", "{,src/}{background,contents,sandboxes,tabs}/**/*.{js,jsx,ts,tsx}"],
    "@remix-run/dev": ["app/{root,entry.client,entry.server}.{js,jsx,ts,tsx}", "app/routes/**/*.{js,jsx,ts,tsx}"],
    "@react-router/dev": ["app/{root,entry.client,entry.server,routes}.{js,jsx,ts,tsx}", "app/routes/**/*.{js,jsx,ts,tsx}"],
}


def strings(text):
    return [m[1] for m in re.finditer(r"'((?:[^'\\]|\\.)*)'", text)]


def main():
    rows = {(package, glob) for package, globs in OWN.items() for glob in globs}
    for path in sorted(Path(sys.argv[1], "packages/knip/src/plugins").glob("*/index.ts")):
        text = path.read_text()
        enablers = re.search(r"const enablers\b[^=]*= *\[(.*?)\]", text, re.S)
        packages = [s for s in strings(enablers[1])] if enablers else []
        packages += [s + "*" for s in re.findall(r"/\^(@[\w-]+)\\/", enablers[1])] if enablers else []
        for found in re.finditer(r"const (?:entry|production|\w*(?:Entry|ENTRY|PATTERNS|Patterns)\w*)\b[^=]*= *\[(.*?)\];", text, re.S):
            for glob in strings(found[1]):
                source = re.search(r"\.[@{(\[]?.*(js|ts|jsx|tsx)\b", glob) and "/" in glob or glob.count("*") > 1 and "/" in glob
                if source and glob[0] != "!" and not re.search(r"\.(md|mdx|marko|d\.ts|json|jsonc|d\.vue\.ts)$|\{(md|vue),?(mdx?)?\}$", glob) and "test" not in glob and "spec" not in glob and "node_modules" not in glob and "package.json" not in glob:
                    rows.update((package, glob) for package in packages)
    print("# Made by bench/v5/entries.py from the plugins of knip, https://github.com/webpro-nl/knip, under this licence:")
    for line in Path(sys.argv[1], "LICENSE").read_text().splitlines():
        print(f"# {line}".rstrip())
    for package, glob in sorted(rows):
        print(f"{package}\t{glob}")


main()
