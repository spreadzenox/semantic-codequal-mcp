"""Pages of the site, in French and in English.

A figure is written `{n:key}` and comes from `numbers.json` (see `numbers.py`); a link to
another page is written `{to:page}`. The rest is plain HTML that uses the classes of
`site/styles.css` and `next.css`.
"""

DRAFT = """<div class="answer"><u>def human_size(n):</u>
    <u>"Size in bytes as text for people, 1 kB is 1000 bytes."</u>
    units = ["bytes", "kB", "MB", "GB", "TB", "PB"]
    i = 0
    while n >= 1000 and i &lt; len(units) - 1:
        n /= 1000
        i += 1
    return f"{n:.1f} {units[i]}"</div>"""

ANSWER = """<div class="answer">$ sci find --code draft.py --path rich/show.py
Read decimal in rich/filesize.py: written otherwise, it may do this job, but not every
result is the same. Extend it, or call it if that difference does not matter.

 <i>58 %  rich/filesize.py:52  decimal</i>
       not interchangeable: with n=5, one returns "5.0 bytes" and the other returns "5 bytes";
       they differ by f"{:.1f} {}" / nothing, i / "kB", n / _to_str and 12 more in these statements;
       4 statements differ</div>"""

LANGUAGES = [
    ("c", "C"), ("php", "PHP"), ("go", "Go"), ("rust", "Rust"), ("csharp", "C#"),
    ("cpp", "C++"), ("typescript", "TypeScript"), ("python", "Python"), ("ruby", "Ruby"), ("javascript", "JavaScript"),
]


def table(caption, head, rows):
    cells = "".join(f"<th>{name}</th>" for name in head)
    lines = "".join(f"<tr><th>{row[0]}</th>{''.join(f'<td>{cell}</td>' for cell in row[1:])}</tr>" for row in rows)
    return f'<div class="table"><table><caption>{caption}</caption><thead><tr>{cells}</tr></thead><tbody>{lines}</tbody></table></div>'


def found(lang):
    """Rewritten functions found, by tool."""
    fr = lang == "fr"
    return table(
        "Où l’outil place la fonction d’origine, {n:near.n} réécritures" if fr else "Where the tool puts the original function, {n:near.n} rewrites",
        ("Outil", "En premier", "Dans les cinq premiers") if fr else ("Tool", "First", "In the first five"),
        [
            ("<strong>sci</strong>", "<b>{n:near.first.sci}</b>", "<b>{n:near.five.sci}</b>"),
            ("jscpd 5.4.4", "{n:near.first.jscpd}", "{n:near.five.jscpd}"),
            ("semble 0.9.2", "{n:near.first.semble}", "{n:near.five.semble}"),
            ("codebase-memory", "{n:near.first.cbm}", "{n:near.five.cbm}"),
        ],
    )


def calls(lang):
    fr = lang == "fr"
    return table(
        "Appels dont la cible exacte est connue" if fr else "Calls whose exact target is known",
        ("Langage", "Part des appels") if fr else ("Language", "Share of calls"),
        [(name, f"{{n:calls.{key}}}") for key, name in LANGUAGES],
    )


def duplicates(lang):
    fr = lang == "fr"
    return table(
        "Rapport des doublons, 19 dépôts jamais regardés, lecture à l’aveugle" if fr else "Duplicate report, 19 repositories nobody had looked at, read blind",
        ("Outil", "Signalements", "Part utile", "Utiles en tout, estimation") if fr else ("Tool", "Reported", "Useful share", "Useful in all, estimate"),
        [
            ("<strong>sci</strong>", "{n:dup.told.sci}", "<b>{n:dup.sci}</b>", "<b>{n:dup.found.sci}</b>"),
            ("codebase-memory", "{n:dup.told.cbm}", "{n:dup.cbm}", "{n:dup.found.cbm}"),
            ("PMD CPD", "{n:dup.told.pmd}", "{n:dup.pmd}", "{n:dup.found.pmd}"),
            ("jscpd, " + ("réglé pour tout trouver" if fr else "set to find everything"), "{n:dup.told.jscpd}", "{n:dup.jscpd}", "{n:dup.found.jscpd}"),
        ],
    )


HOME_FR = f"""<section class="hero plain"><div>
<div class="kicker">sci v{{n:version}} &nbsp;/&nbsp; treize langages</div>
<h1>Votre agent sait-il<br><em>ce qui existe déjà ?</em></h1>
<p>Un agent qui ne connaît pas votre dépôt réécrit ce qui s’y trouve. <strong>sci</strong> le lui dit avant qu’il n’écrive : cette fonction existe, elle est ici, et cette librairie que vous utilisez déjà fait le reste.</p>
<p class="intro">Un seul programme, sur votre machine. Aucun service, aucun GPU, aucune ligne de code envoyée ailleurs.</p>
<div class="actions"><a class="primary" href="{{to:install}}">Installer <span>→</span></a><a href="{{to:results}}">Voir les mesures <span>↘</span></a></div>
</div></section>

<div class="stats">
<a href="{{to:results}}"><b>{{n:find.pct}}</b>des fonctions réécrites par un modèle : l’originale est la première réponse</a>
<a href="{{to:engine}}"><b>13</b>langages, avec le même moteur et les mêmes réponses pour tous</a>
<a href="{{to:results}}"><b>{{n:hook.time}}</b>pour répondre avant une écriture</a>
<a href="{{to:engine}}"><b>{{n:meaning.size}}</b>de table de sens dans le programme, rien à télécharger</a>
</div>

<section>
<div class="kicker">Ce que l’agent lit</div>
<h2>Le même travail, avec d’autres mots</h2>
<p>On demande une fonction qui affiche une taille de fichier. L’agent en écrit une pour <a href="https://github.com/Textualize/rich">rich</a> :</p>
{DRAFT}
<p>Aucune ligne ne ressemble à celle qui existe déjà. sci la trouve, donne sa chance, puis exécute les deux côte à côte pour dire où elles diffèrent :</p>
{ANSWER}
<p class="fine">Réponse réelle. Quand rien ne fait sûrement ce travail, sci le dit et nomme la fonction la plus proche.</p>
</section>

<section>
<div class="kicker">Sans y penser</div>
<h2>L’agent n’a rien à appeler</h2>
<p><code>sci init</code> branche Claude Code, Codex, Cursor, opencode, Antigravity ou Muse Code. Les réponses arrivent d’elles-mêmes, à quatre moments :</p>
<div class="grid">
<div class="card"><h3>À la demande</h3><p>Une courte liste : les fonctions du projet et de ses librairies qui peuvent faire une partie du travail.</p></div>
<div class="card"><h3>Avant un doublon</h3><p>L’écriture est refusée une fois, avec la fonction à appeler et sa place. La même écriture renvoyée passe.</p></div>
<div class="card"><h3>Quand un fichier casse</h3><p>Une ligne, si l’écriture rend illisible un fichier qui se lisait.</p></div>
<div class="card"><h3>Avant de finir</h3><p>Les fonctions qu’il laisse en double dans le projet, et les noms qu’il utilise encore sans que rien ne les déclare.</p></div>
</div>
</section>

<section>
<div class="kicker">Mesures</div>
<h2>Retrouver une fonction réécrite</h2>
<p>Un modèle a réécrit des fonctions d’après leur description, sans voir leur code, dans 11 dépôts en dix langages que personne n’avait regardés. Rien dans sci n’a été réglé dessus. L’outil retrouve-t-il l’originale ?</p>
{found("fr")}
<p>Sur le rapport des doublons d’un dépôt entier, sci est au niveau des meilleurs. <a href="{{to:results}}">Toutes les mesures, et ce qui a échoué</a>.</p>
</section>"""

HOME_EN = f"""<section class="hero plain"><div>
<div class="kicker">sci v{{n:version}} &nbsp;/&nbsp; thirteen languages</div>
<h1>Does your agent know<br><em>what already exists?</em></h1>
<p>An agent that does not know your repository writes again what is already there. <strong>sci</strong> tells it before it writes: this function exists, here, and this library you already use does the rest.</p>
<p class="intro">One program, on your machine. No service, no GPU, no line of code sent anywhere.</p>
<div class="actions"><a class="primary" href="{{to:install}}">Install <span>→</span></a><a href="{{to:results}}">See the measurements <span>↘</span></a></div>
</div></section>

<div class="stats">
<a href="{{to:results}}"><b>{{n:find.pct}}</b>of functions rewritten by a model: the original is the first answer</a>
<a href="{{to:engine}}"><b>13</b>languages, with the same engine and the same answers for all</a>
<a href="{{to:results}}"><b>{{n:hook.time}}</b>to answer before a write</a>
<a href="{{to:engine}}"><b>{{n:meaning.size}}</b>of meaning table inside the program, nothing to download</a>
</div>

<section>
<div class="kicker">What the agent reads</div>
<h2>The same job, in other words</h2>
<p>Someone asks for a function that shows a file size. The agent writes one for <a href="https://github.com/Textualize/rich">rich</a>:</p>
{DRAFT}
<p>No line looks like the one that already exists. sci finds it, gives its chance, then runs the two side by side to say where they differ:</p>
{ANSWER}
<p class="fine">Real answer. When nothing surely does the job, sci says so and names the closest functions.</p>
</section>

<section>
<div class="kicker">Without thinking of it</div>
<h2>The agent has nothing to call</h2>
<p><code>sci init</code> connects Claude Code, Codex, Cursor, opencode, Antigravity or Muse Code. The answers come by themselves, at four moments:</p>
<div class="grid">
<div class="card"><h3>At the request</h3><p>A short list: the functions of the project and of its libraries that may do a part of the work.</p></div>
<div class="card"><h3>Before a duplicate</h3><p>The write is refused once, with the function to call and where it is. The same write sent again goes through.</p></div>
<div class="card"><h3>When a file breaks</h3><p>One line, if the write makes a file unreadable that could be read before.</p></div>
<div class="card"><h3>Before it ends</h3><p>The functions it leaves twice in the project, and the names it still uses though nothing declares them.</p></div>
</div>
</section>

<section>
<div class="kicker">Measured</div>
<h2>Finding a function written again</h2>
<p>A model wrote functions again from their description, without seeing their code, in 11 repositories in ten languages that nobody had looked at. Nothing in sci was tuned on them. Does the tool find the original?</p>
{found("en")}
<p>On the duplicate report of a whole repository, sci is level with the best. <a href="{{to:results}}">All the measurements, and what failed</a>.</p>
</section>"""

RESULTS_FR = f"""<section class="hero plain"><div>
<div class="kicker">Résultats &nbsp;/&nbsp; v{{n:version}}</div>
<h1>Ce qui marche, <em>et ce qui ne marche pas</em></h1>
<p>Mesures faites sur des dépôts publics, chacun figé à un commit. Les listes, les scripts et les tableaux complets sont dans <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/docs/RESULTS.md">RESULTS.md</a>.</p>
</div></section>

<section>
<div class="kicker">Retrouver</div>
<h2>Une fonction réécrite</h2>
{found("fr")}
<p>Avec la description au lieu d’un brouillon, sur {{n:new.n}} questions, sci place l’originale en premier {{n:new.words.first.sci}} fois, semble {{n:new.words.first.semble}}, codebase-memory {{n:new.words.first.cbm}}. jscpd ne répond pas à une phrase.</p>
<p>sci dit à côté de ses réponses combien de fois sur 100 des lecteurs ont trouvé utile une réponse du même genre : {{n:share.reuse}} pour une fonction à réutiliser, {{n:share.long}} pour une longue copie, {{n:share.short}} pour une courte. Cela change beaucoup d’un projet à l’autre.</p>
</section>

<section>
<div class="kicker">Comprendre</div>
<h2>Où va chaque appel</h2>
<p>Pour savoir qu’une fonction est utilisée, ou qu’une librairie fait déjà le travail, il faut savoir où mène chaque appel. La mesure compte tous les appels, librairies comprises. Les cibles données ont été comparées aux compilateurs et à des programmes suivis pendant leur exécution : 99 à 100 % sont justes.</p>
{calls("fr")}
</section>

<section>
<div class="kicker">Rapporter</div>
<h2>Les doublons d’un dépôt entier</h2>
<p>Des lecteurs qui ne savaient pas quel outil parlait ont répondu à une question : faut-il réunir ces copies ?</p>
{duplicates("fr")}
<p>Peu de signalements ont été lus (29 pour sci, 55 à 76 pour les autres) : les marges sont larges, et l’ordre des trois premiers n’est pas certain. Le seuil de sci a été relevé après cette lecture. jscpd trouve autant de copies utiles, au milieu de quatre fois plus de signalements.</p>
</section>

<section>
<div class="kicker">Ce qui a échoué</div>
<h2>À savoir avant d’installer</h2>
<ul class="plain">
<li><strong>L’audit.</strong> <em>La liste</em> : sur {{n:audit.n}} lignes, deux lecteurs en ont jugé {{n:audit.codex}} et {{n:audit.sonnet}} utiles. <em>La liste une fois qu’un agent a lu chaque endroit</em> : un seul modèle en a gardé {{n:audit.kept}}, et un modèle d’une autre famille, qui n’en savait rien, a jugé {{n:audit.sorted}} de celles-là utiles. <code>sci audit</code> demande donc à votre agent de regarder avant de vous répondre.</li>
<li><strong>Le code lent.</strong> Sur des projets jamais vus, un lecteur aurait agi sur une alerte {{n:slow.useful}} environ. Aucun classement par coût estimé n’a fait mieux que le hasard : <code>sci slow</code> dit seulement combien d’endroits peuvent être lents, et ne les montre que si on le demande. Pour savoir, <code>sci slow --run</code> lance vos tests et compte les requêtes (Python avec SQLite).</li>
<li><strong>Les librairies.</strong> La bonne fonction est dans les cinq premières réponses {{n:libs.top5}} du temps.</li>
<li><strong>Les agents réels.</strong> Sur des cas difficiles choisis pour cela, quatre agents réutilisent bien plus souvent l’existant (Claude Sonnet : 43 essais sur 66 avec sci, 9 sans), mais trois sur quatre y passent 20 à 43 s de plus par tâche. Sur des tâches où les agents trouvent déjà la fonction, aucun effet prouvé. Et sci ne change rien aux lenteurs qu’un agent laisse derrière lui.</li>
<li><strong>Les dépôts scellés.</strong> Trente et un dépôts, ouverts une seule fois par le programme terminé, face à des seuils écrits avant. Un seul seuil est tenu : le code inutilisé dit sûr à enlever l’est à 91 %. Manqués : 49 % des doublons annoncés valent une fusion (80 visés), 70 % des premières lignes de l’audit sont utiles (90 visés), 58 % des doublons et 2 % des lenteurs vus par un lecteur sont trouvés (85 et 60 visés).</li>
<li><strong>Les juges.</strong> Les lecteurs étaient des modèles d’IA, pas des personnes. Ils ignoraient de quel outil venait chaque réponse.</li>
</ul>
</section>"""

RESULTS_EN = f"""<section class="hero plain"><div>
<div class="kicker">Results &nbsp;/&nbsp; v{{n:version}}</div>
<h1>What works, <em>and what does not</em></h1>
<p>Measured on pinned public repositories, ten per language. The lists, the scripts and the full tables are in <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/docs/RESULTS.md">RESULTS.md</a>.</p>
</div></section>

<section>
<div class="kicker">Find</div>
<h2>A function written again</h2>
{found("en")}
<p>With the description instead of a draft, on {{n:new.n}} questions, sci puts the original first {{n:new.words.first.sci}} times, semble {{n:new.words.first.semble}}, codebase-memory {{n:new.words.first.cbm}}. jscpd does not answer a sentence.</p>
<p>Beside its answers, sci says how many times in 100 readers found one of that kind useful: {{n:share.reuse}} for a function to reuse, {{n:share.long}} for a long copy, {{n:share.short}} for a short one. It varies a lot from one project to the next.</p>
</section>

<section>
<div class="kicker">Understand</div>
<h2>Where each call goes</h2>
<p>To know that a function is used, or that a library already does the work, one must know where each call leads. The measure counts every call, libraries included. The targets given were compared with the compilers and with programs traced while they ran: 99 to 100 % are right.</p>
{calls("en")}
</section>

<section>
<div class="kicker">Report</div>
<h2>The duplicates of a whole repository</h2>
<p>Readers who did not know which tool was speaking answered one question: should these copies be merged?</p>
{duplicates("en")}
<p>Few reports were read (29 for sci, 55 to 76 for the others): the margins are wide, and the order of the first three is not certain. The bar of sci was raised after this reading. jscpd finds as many useful copies, among four times as many reports.</p>
</section>

<section>
<div class="kicker">What failed</div>
<h2>Know this before you install</h2>
<ul class="plain">
<li><strong>The audit.</strong> <em>The list</em>: of {{n:audit.n}} lines, two readers called {{n:audit.codex}} and {{n:audit.sonnet}} useful. <em>The list once an agent has read each place</em>: one model kept {{n:audit.kept}} of them, and a model of another family, which did not know, called {{n:audit.sorted}} of those useful. So <code>sci audit</code> asks your agent to look before it tells you.</li>
<li><strong>Slow code.</strong> On projects never seen, a reader would have acted on about {{n:slow.useful}} alerts. No order by estimated cost did better than chance: <code>sci slow</code> only says how many places may be slow, and shows them if asked. To know, <code>sci slow --run</code> runs your tests and counts the queries (Python with SQLite).</li>
<li><strong>Libraries.</strong> The right function is in the first five answers {{n:libs.top5}} of the time.</li>
<li><strong>Real agents.</strong> On hard cases chosen for it, four agents reuse what exists far more often (Claude Sonnet: 43 trials of 66 with sci, 9 without), but three of the four take 20 to 43 s more a task. On tasks where agents already find the function, no proven effect. And sci changes nothing to the slow code that an agent leaves behind.</li>
<li><strong>The sealed repositories.</strong> Thirty-one repositories, opened once by the finished program, against bars written before. One bar is held: unused code called safe to remove is, 91 % of the time. Missed: 49 % of the duplicates told are worth merging (aim 80), 70 % of the first lines of the audit are useful (aim 90), 58 % of the duplicates and 2 % of the slow places that a reader saw are found (aims 85 and 60).</li>
<li><strong>The judges.</strong> The readers were AI models, not people. They did not know which tool each answer came from.</li>
</ul>
</section>"""

ENGINE_FR = """<section class="hero plain"><div>
<div class="kicker">Moteur &nbsp;/&nbsp; un seul pour treize langages</div>
<h1>Tout devient <em>le même arbre</em></h1>
<p>Une boucle est une boucle, en Go comme en PHP. sci traduit chaque langage dans un seul vocabulaire, puis tout le reste n’est écrit qu’une fois. Un langage de plus, c’est un petit traducteur de plus.</p>
</div></section>

<section>
<div class="grid">
<div class="card"><h3>Lire</h3><p>Chaque fichier devient un arbre commun : fonctions, boucles, appels, textes. Un fichier illisible n’arrête jamais les autres.</p></div>
<div class="card"><h3>Relier</h3><p>Imports, types et classes disent où mène chaque appel, jusque dans les librairies installées.</p></div>
<div class="card"><h3>Chercher</h3><p>Les mots du code, sa forme et une table de sens de {n:meaning.size}, apprise pour cela. Aucun réseau de neurones à faire tourner.</p></div>
<div class="card"><h3>Estimer</h3><p>De petits arbres de décision donnent une chance, avec les mêmes règles pour tous les langages, y compris un langage jamais vu. Un petit réseau relit les deux fonctions côte à côte.</p></div>
<div class="card"><h3>Exécuter</h3><p>Les deux fonctions tournent dans un interpréteur interne, sans fichier, sans réseau et sans processus. sci montre la première entrée où elles diffèrent.</p></div>
<div class="card"><h3>Corriger</h3><p><code>sci fix</code> écrit la correction quand elle est sûre : une fonction gardée, les autres remplacées par un appel.</p></div>
</div>
</section>

<section>
<div class="kicker">Appris</div>
<h2>Ce que les modèles ajoutent aux règles</h2>
<p>Pour décider si deux copies méritent d’être réunies, la qualité du classement passe de {n:pair.rules} avec les règles seules à {n:pair.model} avec le modèle, sur des dépôts jamais vus (1 serait parfait). Sur un langage retiré de l’apprentissage, elle reste à {n:pair.unseen}.</p>
<p>Pour reconnaître le même travail écrit autrement, elle passe de {n:again.before} à {n:again.now}.</p>
<p class="fine">Les étiquettes viennent de modèles ouverts et de vrais dépôts, jamais des lecteurs qui ont jugé les résultats. Sources et licences : <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/THIRD-PARTY.md">THIRD-PARTY.md</a>.</p>
</section>

<section>
<div class="kicker">Ouvert</div>
<h2>Ajouter un langage</h2>
<p>Le traducteur d’un langage ne connaît que sa grammaire. Les doublons, la recherche, les chances et les corrections suivent. <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/docs/ADDING-A-LANGUAGE.md">Le guide</a>.</p>
</section>"""

ENGINE_EN = """<section class="hero plain"><div>
<div class="kicker">Engine &nbsp;/&nbsp; one for thirteen languages</div>
<h1>Everything becomes <em>the same tree</em></h1>
<p>A loop is a loop, in Go as in PHP. sci translates each language into one vocabulary, and all the rest is written once. One more language is one more small translator.</p>
</div></section>

<section>
<div class="grid">
<div class="card"><h3>Read</h3><p>Each file becomes a common tree: functions, loops, calls, texts. An unreadable file never stops the others.</p></div>
<div class="card"><h3>Link</h3><p>Imports, types and classes tell where each call leads, into the installed libraries too.</p></div>
<div class="card"><h3>Search</h3><p>The words of the code, its shape and a table of meanings of {n:meaning.size}, trained for this. No neural network to run.</p></div>
<div class="card"><h3>Estimate</h3><p>Small decision trees give a chance, with the same rules for every language, one never seen included. A small network then reads the two functions side by side.</p></div>
<div class="card"><h3>Run</h3><p>The two functions run in an interpreter inside sci, with no file, no network and no process. sci shows the first input on which they differ.</p></div>
<div class="card"><h3>Correct</h3><p><code>sci fix</code> writes the correction when it is sure: one function kept, the others replaced by a call.</p></div>
</div>
</section>

<section>
<div class="kicker">Learned</div>
<h2>What the models add to the rules</h2>
<p>To decide whether two copies are worth merging, the quality of the ranking goes from {n:pair.rules} with rules alone to {n:pair.model} with the model, on repositories never seen (1 would be perfect). On a language left out of the training, it stays at {n:pair.unseen}.</p>
<p>To recognise the same job written differently, it goes from {n:again.before} to {n:again.now}.</p>
<p class="fine">The labels come from open models and real repositories, never from the readers who judged the results. Sources and licences: <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/THIRD-PARTY.md">THIRD-PARTY.md</a>.</p>
</section>

<section>
<div class="kicker">Open</div>
<h2>Add a language</h2>
<p>The translator of a language only knows its grammar. Duplicates, search, chances and corrections follow. <a href="https://github.com/spreadzenox/semantic-codequal-mcp/blob/main/docs/ADDING-A-LANGUAGE.md">The guide</a>.</p>
</section>"""

DEPTH_FR = """<section class="hero plain"><div>
<div class="kicker">Profondeur &nbsp;/&nbsp; version 3</div>
<h1>Il n’y a <em>plus de niveaux</em></h1>
<p>La version 3 demandait de choisir entre trois niveaux, avec jusqu’à deux téléchargements de modèles. La version 4 n’en a plus qu’un : les modèles sont dans le programme, et ils sont toujours actifs.</p>
<p>Le paramètre <code>depth</code> et la commande <code>sci models</code> ont disparu. Relancez <code>sci init</code> dans vos projets pour mettre la configuration à jour.</p>
<div class="actions"><a class="primary" href="{to:engine}">Comment sci fonctionne <span>→</span></a><a href="{to:install}">Installer <span>↘</span></a></div>
</div></section>"""

DEPTH_EN = """<section class="hero plain"><div>
<div class="kicker">Depth &nbsp;/&nbsp; version 3</div>
<h1>There are <em>no more levels</em></h1>
<p>Version 3 asked you to choose between three depths, with up to two downloads of models. Version 4 has only one: the models are inside the program, and always on.</p>
<p>The <code>depth</code> parameter and the <code>sci models</code> command are gone. Run <code>sci init</code> again in your projects to update their configuration.</p>
<div class="actions"><a class="primary" href="{to:engine}">How sci works <span>→</span></a><a href="{to:install}">Install <span>↘</span></a></div>
</div></section>"""

# Shown in the Install pages while the release files are not online (`build.py --before-release`).
BEFORE_RELEASE = {
    "fr": '<div class="note"><b>La version {n:version} n’est pas encore téléchargeable.</b> La commande ci-dessous s’arrête sans rien installer.</div>\n',
    "en": '<div class="note"><b>Version {n:version} cannot be downloaded yet.</b> The command below stops without installing anything.</div>\n',
}

# Shown in their place once the release is online.
AFTER_RELEASE = {
    "fr": '<p>Le code source, les versions et leurs empreintes sont sur <a href="https://github.com/spreadzenox/semantic-codequal-mcp">GitHub</a>, sous licence MIT ou Apache-2.0.</p>\n',
    "en": '<p>The source code, the releases and their digests are on <a href="https://github.com/spreadzenox/semantic-codequal-mcp">GitHub</a>, under the MIT or Apache-2.0 licence.</p>\n',
}

INSTALL_FR = """<section class="hero plain"><div>
<div class="kicker">Installation</div>
<h1>Un programme, <em>deux commandes</em></h1>
<p>sci est un seul exécutable de {n:size.binary}, pour Linux et macOS.</p>
{release:note}</div></section>

<section>
<ol class="steps">
<li><h3>Installer sci</h3>
<pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh</pre>
<p>Le script télécharge l’exécutable ({n:size.archive}), vérifie son empreinte et le place dans <code>~/.local/bin</code>. Vous pouvez le lire d’abord : <a href="/install.sh">install.sh</a>.</p></li>
<li><h3>Brancher votre agent</h3>
<pre>cd votre-projet
sci init          # ou : sci init claude, codex, cursor, opencode, antigravity, muse</pre>
<p>La commande configure l’agent pour ce projet et lit le code une première fois. Avec <code>--dry-run</code>, elle montre ce qu’elle écrirait sans rien toucher.</p></li>
<li><h3>Travailler comme avant</h3>
<p>sci parle à l’agent à chaque demande et avant chaque écriture. Pour voir vous-même ce qui vaut le plus un nettoyage, puis tout ce que le projet contient en double :</p>
<pre>sci audit
sci duplicates</pre></li>
</ol>
</section>

<section>
<div class="kicker">Options</div>
<h2>Selon ce que vous voulez</h2>
<div class="grid">
<div class="card"><h3>Dans la CI</h3><p>L’action écrit dans le résumé ce qu’une pull request répète. Elle n’échoue que si vous le demandez : <code>fail: true</code>.</p><pre>- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v5</pre></div>
<div class="card"><h3>Hors ligne</h3><p>Copiez les fichiers de la version sur la machine, puis :</p><pre>sh install.sh --from ./dossier</pre></div>
<div class="card"><h3>Depuis les sources</h3><p>Avec Rust et un compilateur C :</p><pre>cargo build --locked --release -p sci-app</pre></div>
</div>
</section>

<section>
<div class="kicker">Venant de la version 3</div>
<h2>Relancez <code>sci init</code></h2>
<p>La configuration des agents a changé, et les modèles à télécharger ont disparu : vous pouvez supprimer <code>~/.local/share/sci</code>. Le fichier <code>.sci-gate.toml</code> n’est plus lu.</p>
<p class="fine">Désinstaller : supprimez <code>~/.local/bin/sci</code>, puis les entrées <code>sci</code> de la configuration de votre agent. L’index d’un projet vit dans <code>.git/sci-v4</code>.</p>
</section>"""

INSTALL_EN = """<section class="hero plain"><div>
<div class="kicker">Install</div>
<h1>One program, <em>two commands</em></h1>
<p>sci is a single executable of {n:size.binary}, for Linux and macOS.</p>
{release:note}</div></section>

<section>
<ol class="steps">
<li><h3>Install sci</h3>
<pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh</pre>
<p>The script downloads the executable ({n:size.archive}), checks its digest and puts it in <code>~/.local/bin</code>. You can read it first: <a href="/install.sh">install.sh</a>.</p></li>
<li><h3>Connect your agent</h3>
<pre>cd your-project
sci init          # or: sci init claude, codex, cursor, opencode, antigravity, muse</pre>
<p>The command configures the agent for this project and reads the code a first time. With <code>--dry-run</code> it shows what it would write and touches nothing.</p></li>
<li><h3>Work as before</h3>
<p>sci speaks to the agent at each request and before each write. To see for yourself what is most worth cleaning, then all that the project holds twice:</p>
<pre>sci audit
sci duplicates</pre></li>
</ol>
</section>

<section>
<div class="kicker">Options</div>
<h2>Depending on what you want</h2>
<div class="grid">
<div class="card"><h3>In CI</h3><p>The action writes in the summary what a pull request repeats. It fails only if you ask: <code>fail: true</code>.</p><pre>- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v5</pre></div>
<div class="card"><h3>Offline</h3><p>Copy the release files to the machine, then:</p><pre>sh install.sh --from ./folder</pre></div>
<div class="card"><h3>From source</h3><p>With Rust and a C compiler:</p><pre>cargo build --locked --release -p sci-app</pre></div>
</div>
</section>

<section>
<div class="kicker">Coming from version 3</div>
<h2>Run <code>sci init</code> again</h2>
<p>The configuration of the agents changed, and there are no more models to download: you can delete <code>~/.local/share/sci</code>. The file <code>.sci-gate.toml</code> is no longer read.</p>
<p class="fine">To uninstall: delete <code>~/.local/bin/sci</code>, then the <code>sci</code> entries of your agent’s configuration. The index of a project lives in <code>.git/sci-v4</code>.</p>
</section>"""


def page(fr, en):
    keys = ("title", "description", "body")
    return {"fr": dict(zip(keys, fr)), "en": dict(zip(keys, en))}


PAGES = {
    "home": page(
        ("sci — votre agent sait-il ce qui existe déjà ?", "sci dit aux agents de code ce que le projet et ses librairies font déjà, avant qu’ils n’écrivent. Treize langages, en local.", HOME_FR),
        ("sci — does your agent know what already exists?", "sci tells coding agents what the project and its libraries already do, before they write. Thirteen languages, locally.", HOME_EN),
    ),
    "results": page(
        ("Résultats — sci", "Ce que sci trouve, comparé aux autres outils, et ce qui a échoué.", RESULTS_FR),
        ("Results — sci", "What sci finds, compared with other tools, and what failed.", RESULTS_EN),
    ),
    "engine": page(
        ("Moteur — sci", "Comment sci lit treize langages avec un seul moteur.", ENGINE_FR),
        ("Engine — sci", "How sci reads thirteen languages with one engine.", ENGINE_EN),
    ),
    "depth": page(
        ("Profondeur — sci", "Les niveaux de la version 3 ont disparu.", DEPTH_FR),
        ("Depth — sci", "The depth levels of version 3 are gone.", DEPTH_EN),
    ),
    "install": page(
        ("Installation — sci", "Installer sci : un exécutable, deux commandes.", INSTALL_FR),
        ("Install — sci", "Install sci: one executable, two commands.", INSTALL_EN),
    ),
}
