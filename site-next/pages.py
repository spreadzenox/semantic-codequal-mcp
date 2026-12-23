"""Pages of the v3.2 site, in French and in English.

A figure is written `{n:key}` and comes from `numbers.json` (see `collect.py`); a link to
another page is written `{to:page}`. Nothing else is substituted: the rest is plain HTML
that uses the classes of `site/styles.css` and `next.css`.
"""

ANSWER = """<div class="answer">{
  "tool": "check_diff",
  "verdict": "WARN",
  "recommendation": <i>"Probable duplicate (learned, p = 1.00): `pick_bool` at rich/_pick.py:1
      and `resolve_flag` at rich/flag_resolver.py:4. Open both: if they do the same job,
      keep one. Advisory, the verdict does not depend on it."</i>,
  "data": { "ml": { "probable_duplicates": [ {
      "names": ["pick_bool", "resolve_flag"],
      "p_duplicate": <u>1.0</u>, "is_duplicate": true,
      "evidence": "ML_CALIBRATED", "proof_level": "P1_HEURISTIC"
  } ] } }
}</div>"""

AUDIT_ROWS = [
    ("strict_f1", "Doublons : F1 strict", "Duplicates: strict F1"),
    ("type34_f1", "Doublons réécrits (types 3 et 4) : F1", "Rewritten duplicates (types 3 and 4): F1"),
    ("span_f1", "Lignes en double dans une fonction : F1", "Duplicated lines inside a function: F1"),
    ("recall10", "Fonction existante retrouvée dans les 10 premières", "Existing function found in the first 10"),
    ("action_f1", "Fonctions coûteuses signalées : F1", "Costly functions flagged: F1"),
    ("top1", "Ligne coûteuse désignée en premier", "Costly line named first"),
]


def audit_table(lang: str) -> str:
    head = {
        "fr": ("Mesure", "Sans modèle", "Niveau 1", "Niveau 2"),
        "en": ("Measure", "No model", "Depth 1", "Depth 2"),
    }[lang]
    caption = {
        "fr": "Split d’audit, tenu à l’écart de l’entraînement : {n:audit.pairs} paires, {n:audit.cost_functions} fonctions",
        "en": "Audit split, held out from training: {n:audit.pairs} pairs, {n:audit.cost_functions} functions",
    }[lang]
    rows = "".join(
        f"<tr><th>{fr if lang == 'fr' else en}</th><td>{{n:audit.base.{key}}}</td>"
        f"<td>{{n:audit.d1.{key}}}</td><td>{{n:audit.d2.{key}}}</td></tr>"
        for key, fr, en in AUDIT_ROWS
    )
    cells = "".join(f"<th>{name}</th>" for name in head)
    return f'<div class="table"><table><caption>{caption}</caption><thead><tr>{cells}</tr></thead><tbody>{rows}</tbody></table></div>'


def levels(lang: str) -> str:
    if lang == "fr":
        return """<div class="levels">
<div class="level"><h3>Niveau 0</h3><small>déterministe</small>
Le moteur seul : analyse, alignement, preuves bornées, bornes de coût exactes. C’est lui qui peut bloquer.
<dl><dt>Téléchargement</dt><dd>aucun</dd><dt>Par modification</dt><dd>{n:latency.d0.edit}</dd><dt>Mémoire en session</dt><dd>{n:latency.d0.memory}</dd></dl></div>
<div class="level"><h3>Niveau 1</h3><small>par défaut une fois les modèles installés</small>
Deux petits réseaux lisent les mesures du moteur. Ils répondent « ces deux fonctions sont-elles des doublons ? » et désignent la ligne coûteuse d’une fonction.
<dl><dt>Téléchargement</dt><dd>{n:size.models_depth1}</dd><dt>Par modification</dt><dd>{n:latency.d1.edit}</dd><dt>Mémoire en session</dt><dd>{n:latency.d1.memory}</dd></dl></div>
<div class="level"><h3>Niveau 2</h3><small>quand l’agent peut attendre</small>
Un encodeur de code tourne sur votre processeur. sci retrouve une fonction par son sens, même réécrite, et montre les fonctions existantes les plus proches de chaque modification.
<dl><dt>Téléchargement</dt><dd>{n:size.models_depth2}</dd><dt>Par modification</dt><dd>{n:latency.d2.edit}</dd><dt>Mémoire en session</dt><dd>{n:latency.d2.memory}</dd></dl></div>
</div>"""
    return """<div class="levels">
<div class="level"><h3>Depth 0</h3><small>deterministic</small>
The engine alone: parsing, alignment, bounded proofs, exact cost bounds. It is the only part that can block.
<dl><dt>Download</dt><dd>none</dd><dt>Per edit</dt><dd>{n:latency.d0.edit}</dd><dt>Memory in a session</dt><dd>{n:latency.d0.memory}</dd></dl></div>
<div class="level"><h3>Depth 1</h3><small>the default once the models are installed</small>
Two small networks read what the engine measures. They answer “are these two functions duplicates?” and point at the costly line of a function.
<dl><dt>Download</dt><dd>{n:size.models_depth1}</dd><dt>Per edit</dt><dd>{n:latency.d1.edit}</dd><dt>Memory in a session</dt><dd>{n:latency.d1.memory}</dd></dl></div>
<div class="level"><h3>Depth 2</h3><small>when the agent can wait</small>
A code encoder runs on your processor. sci finds a function by what it means, even rewritten, and shows the existing functions closest to each change.
<dl><dt>Download</dt><dd>{n:size.models_depth2}</dd><dt>Per edit</dt><dd>{n:latency.d2.edit}</dd><dt>Memory in a session</dt><dd>{n:latency.d2.memory}</dd></dl></div>
</div>"""


HOME_FR = (
    """<section class="hero plain"><div>
<div class="kicker">sci v{n:version} &nbsp;/&nbsp; moteur hybride</div>
<h1>Votre agent sait-il<br><em>ce qui existe déjà ?</em></h1>
<p>Quand un agent IA modifie un grand dépôt, il réécrit des fonctions qui existent et ajoute des boucles coûteuses sans le voir. <strong>sci</strong> lui répond avant et après chaque modification : un moteur déterministe prouve ce qui peut l’être, de petits modèles donnent une probabilité là où il n’y a pas de preuve.</p>
<p class="intro">Un seul programme Rust, sur votre machine. Aucun service, aucun GPU, aucune ligne de code envoyée ailleurs.</p>
<div class="actions"><a class="primary" href="{to:install}">Installer en deux minutes <span>→</span></a><a href="{to:results}">Voir les mesures <span>↘</span></a></div>
</div></section>

<div class="stats">
<a href="{to:results}"><b>{n:audit.base.strict_f1} → {n:audit.d2.strict_f1}</b>doublons reconnus, F1 sur l’audit, sans puis avec les modèles</a>
<a href="{to:results}"><b>{n:blind.d0.top10_pct} → {n:blind.d2.top10_pct}</b>fonctions réécrites à l’aveugle retrouvées dans les 10 premières</a>
<a href="{to:depth}"><b>{n:latency.d1.extra}</b>de plus par modification au niveau 1</a>
<a href="{to:results}"><b>{n:audit.d2.false_alerts}</b>fausses alertes de coût sur les fonctions déjà optimales de l’audit</a>
</div>

<section>
<div class="kicker">Ce que l’agent lit</div>
<h2>Une probabilité, pas « indéterminé »</h2>
<p>Un agent écrit dans <a href="https://github.com/Textualize/rich">rich</a> une fonction <code>resolve_flag</code>. Elle existe déjà sous le nom <code>pick_bool</code>. Aucune preuve formelle ne relie les deux, donc le moteur déterministe se tait. Au niveau 1, la réponse de <code>check_diff</code> le dit en une phrase, puis donne le détail :</p>
"""
    + ANSWER
    + """
<p class="fine">Réponse réelle, champs abrégés. Le verdict vient du moteur déterministe et de la politique du dépôt. La phrase et la probabilité sont un avis : elles ne peuvent faire échouer aucun contrôle.</p>
</section>

<section>
<div class="kicker">Profondeur</div>
<h2>Trois niveaux, un seul paramètre</h2>
<p>L’agent dit combien de temps il peut attendre, comme un budget de réflexion. <a href="{to:depth}">Ce que chaque niveau coûte et rapporte</a>.</p>
"""
    + levels("fr")
    + """
</section>

<section>
<div class="kicker">Mesures</div>
<h2>Meilleur que le moteur seul, sur chaque mesure de l’audit</h2>
<p>Règle fixée avant de regarder : le moteur avec modèles doit battre le moteur sans modèle sur chaque mesure, sur des données qu’il n’a jamais vues.</p>
"""
    + audit_table("fr")
    + """
<p class="fine">Ces données d’audit sont des paires de benchmark et des motifs de coût construits. Sur de vrais dépôts, les gains sont réels mais plus modestes, et la probabilité annoncée est trop optimiste : <a href="{to:results}">les mesures sur code réel et les limites</a>.</p>
</section>

<section>
<div class="kicker">Garanties</div>
<h2>Ce que les modèles ne peuvent pas faire</h2>
<div class="grid">
<div class="card"><h3>Bloquer</h3><p>Seul le moteur déterministe, sous la politique versionnée dans votre dépôt, peut répondre <code>FAIL</code>. Une probabilité reste un avis.</p></div>
<div class="card"><h3>Deviner</h3><p>Un modèle qui n’est pas sûr s’abstient et donne sa raison. Un bundle qui n’a pas passé son audit est refusé au chargement.</p></div>
<div class="card"><h3>Sortir de la machine</h3><p>Tout tourne en local, encodeur compris. Le téléchargement des modèles est le seul accès au réseau, et il est vérifié par empreinte.</p></div>
</div>
</section>"""
)

HOME_EN = (
    """<section class="hero plain"><div>
<div class="kicker">sci v{n:version} &nbsp;/&nbsp; hybrid engine</div>
<h1>Does your agent know<br><em>what already exists?</em></h1>
<p>When an AI agent edits a large repository, it rewrites functions that exist and adds costly loops without seeing them. <strong>sci</strong> answers before and after each edit: a deterministic engine proves what can be proved, small models give a probability where there is no proof.</p>
<p class="intro">One Rust program, on your machine. No service, no GPU, no line of code sent anywhere.</p>
<div class="actions"><a class="primary" href="{to:install}">Install in two minutes <span>→</span></a><a href="{to:results}">See the measurements <span>↘</span></a></div>
</div></section>

<div class="stats">
<a href="{to:results}"><b>{n:audit.base.strict_f1} → {n:audit.d2.strict_f1}</b>duplicates recognised, F1 on the audit, without then with the models</a>
<a href="{to:results}"><b>{n:blind.d0.top10_pct} → {n:blind.d2.top10_pct}</b>functions rewritten blind and found in the first 10</a>
<a href="{to:depth}"><b>{n:latency.d1.extra}</b>more per edit at depth 1</a>
<a href="{to:results}"><b>{n:audit.d2.false_alerts}</b>false cost alerts on the audit’s already optimal functions</a>
</div>

<section>
<div class="kicker">What the agent reads</div>
<h2>A probability, not “unknown”</h2>
<p>An agent writes a function <code>resolve_flag</code> in <a href="https://github.com/Textualize/rich">rich</a>. It already exists as <code>pick_bool</code>. No formal proof links the two, so the deterministic engine stays silent. At depth 1, the answer of <code>check_diff</code> says it in one sentence, then gives the detail:</p>
"""
    + ANSWER
    + """
<p class="fine">A real answer, fields shortened. The verdict comes from the deterministic engine and the repository’s policy. The sentence and the probability are advice: they cannot fail a check.</p>
</section>

<section>
<div class="kicker">Depth</div>
<h2>Three levels, one parameter</h2>
<p>The agent says how long it can wait, like a thinking budget. <a href="{to:depth}">What each level costs and buys</a>.</p>
"""
    + levels("en")
    + """
</section>

<section>
<div class="kicker">Measurements</div>
<h2>Better than the engine alone, on every audit measure</h2>
<p>The rule was set before looking: the engine with models must beat the engine without them on every measure, on data it has never seen.</p>
"""
    + audit_table("en")
    + """
<p class="fine">This audit data is benchmark pairs and constructed cost patterns. On real repositories the gains are real but smaller, and the announced probability is too optimistic: <a href="{to:results}">measurements on real code, and the limits</a>.</p>
</section>

<section>
<div class="kicker">Guarantees</div>
<h2>What the models cannot do</h2>
<div class="grid">
<div class="card"><h3>Block</h3><p>Only the deterministic engine, under the policy versioned in your repository, can answer <code>FAIL</code>. A probability stays advice.</p></div>
<div class="card"><h3>Guess</h3><p>A model that is not sure abstains and gives its reason. A bundle that did not pass its audit is refused at load.</p></div>
<div class="card"><h3>Leave the machine</h3><p>Everything runs locally, the encoder included. Downloading the models is the only network access, and it is checked by digest.</p></div>
</div>
</section>"""
)


def table(caption: str, head: tuple[str, ...], rows: list[tuple[str, ...]]) -> str:
    """A table whose first column names the row; a cell in `**…**` is set in bold."""

    def cell(text: str) -> str:
        return f"<td><b>{text[2:-2]}</b></td>" if text.startswith("**") else f"<td>{text}</td>"

    body = "".join(f"<tr><th>{row[0]}</th>{''.join(cell(c) for c in row[1:])}</tr>" for row in rows)
    cells = "".join(f"<th>{name}</th>" for name in head)
    return f'<div class="table"><table><caption>{caption}</caption><thead><tr>{cells}</tr></thead><tbody>{body}</tbody></table></div>'


def by_depth(key: str, bold: bool = False) -> tuple[str, str, str]:
    """The same figure at depths 0, 1 and 2."""
    last = f"{{n:{key.format(d=2)}}}"
    return (f"{{n:{key.format(d=0)}}}", f"{{n:{key.format(d=1)}}}", f"**{last}**" if bold else last)


def by_depth_audit(metric: str) -> tuple[str, str, str]:
    """An audit measure without a model, at depth 1 and at depth 2."""
    return (f"{{n:audit.base.{metric}}}", f"{{n:audit.d1.{metric}}}", f"{{n:audit.d2.{metric}}}")


def field_section(lang: str) -> str:
    """The findings read one by one on small repositories, before writing to their maintainers."""
    kinds = ("duplicated", "probable", "costly")

    def rows(labels):
        return [
            (label, f"{{n:field.{kind}.read}}", f"{{n:field.{kind}.kept}}") for label, kind in zip(labels, kinds, strict=True)
        ]

    if lang == "fr":
        return (
            """<section>
<div class="kicker">Sur des dépôts inconnus</div>
<h2>{n:field.repositories} petits dépôts, trouvaille par trouvaille</h2>
<p>Avant d’écrire à des mainteneurs, nous avons lancé sci au niveau 1 sur {n:field.repositories} dépôts publics d’une cinquantaine d’étoiles ({n:field.lines} lignes de Python) et lu les premières trouvailles de chacun, dans le code livré. La question posée à chaque fois : le mainteneur l’approuverait-il en une minute ?</p>
"""
            + table(
                "Trouvailles lues une à une",
                ("", "Lues", "Gardées"),
                rows(
                    (
                        "Code dupliqué (plages alignées par le moteur)",
                        "Doublons probables (modèle appris)",
                        "Code coûteux (règles du moteur)",
                    )
                ),
            )
            + """<p>Les doublons alignés tiennent : quatre sur dix valent un message, et les autres sont surtout des jumeaux voulus (version synchrone et asynchrone, une implémentation par fournisseur). Aucune alerte de coût n’a été gardée : les règles reconnaissent une forme et ignorent la taille des données. Une boucle sur cinq éléments, une boucle de pagination, une migration. Un agent qui modifie la fonction peut juger l’alerte ; dans un rapport envoyé à quelqu’un d’autre, c’est du bruit.</p>
<p class="fine">La lecture a été faite de notre côté, avec un assistant IA. Aucun message n’a encore été envoyé : personne d’extérieur n’a confirmé ces trouvailles.</p>
</section>
"""
        )
    return (
        """<section>
<div class="kicker">On repositories we did not know</div>
<h2>{n:field.repositories} small repositories, finding by finding</h2>
<p>Before writing to maintainers, we ran sci at depth 1 on {n:field.repositories} public repositories of around 50 stars ({n:field.lines} lines of Python) and read the top findings of each, in code that ships. The question each time: would the maintainer agree in a minute?</p>
"""
        + table(
            "Findings read one by one",
            ("", "Read", "Kept"),
            rows(
                (
                    "Duplicated code (ranges aligned by the engine)",
                    "Probable duplicates (learned model)",
                    "Costly code (the engine’s rules)",
                )
            ),
        )
        + """<p>Aligned duplicates hold up: four in ten are worth a message, and the others are mostly twins made on purpose (a synchronous and an asynchronous version, one implementation per backend). No cost alert was kept: the rules match a shape and do not know the size of the data. A loop over five items, a pagination loop, a migration. An agent editing the function can judge the alert; in a report sent to someone else it is noise.</p>
<p class="fine">The reading was done on our side, with an AI assistant. No message has been sent yet: nobody outside has confirmed these findings.</p>
</section>
"""
    )


def agents_section(lang: str) -> str:
    """Live agent trials: shown once `agent_ab.json` has been collected."""
    import json
    import pathlib

    numbers = pathlib.Path(__file__).with_name("numbers.json")
    if not numbers.exists() or "agents.model" not in json.loads(numbers.read_text()):
        return ""
    arms = ("v31", "depth1", "depth2")
    row = lambda key: tuple(f"{{n:agents.{key.replace('@', arm)}}}" for arm in arms)  # noqa: E731
    if lang == "fr":
        return (
            """<section>
<div class="kicker">Avec de vrais agents</div>
<h2>Un agent, le même travail, trois versions de sci</h2>
<p>Un agent ({n:agents.model}) reçoit une tâche dans un dépôt réel et les outils de sci. Seul change ce que sci lui répond : la v3.1 déterministe, puis la v3.2 au niveau 1 et au niveau 2. {n:agents.trials} essais, faits deux fois : {n:agents.both.trials} en tout.</p>
"""
            + table(
                "Essais en conditions réelles",
                ("", "v3.1", "Niveau 1", "Niveau 2"),
                [
                    ("Tests de la tâche réussis", *row("both.@.passed")),
                    ("Fonction existante réutilisée, premier passage", *row("run1.@.reused")),
                    ("Fonction existante réutilisée, second passage", *row("@.reused")),
                    ("Fonction existante réutilisée, les deux passages", *row("both.@.reused")),
                    ("Doublons laissés dans le dépôt", *row("both.@.duplicates")),
                    ("Essais où l’agent a lu une probabilité", *row("both.@.saw_probability")),
                    ("Temps passé dans sci par essai, médiane", *row("@.mcp_ms")),
                ],
            )
            + """<p>Au niveau 2, la recherche par le sens liste la fonction existante dans {n:agents.read.search_listed} essais où il y en a une, en première ou deuxième position dans {n:agents.read.search_top2}. Au niveau 1, l’agent n’a lu aucune probabilité : d’un passage à l’autre, en comptant les quatre passages faits sur des constructions antérieures, son score vaut {n:agents.all.depth1.by_run} sur 10 avec les mêmes réponses de sci, et celui de la v3.1 {n:agents.all.v31.by_run}. Cet écart est la variabilité de l’agent, pas un effet de sci.</p>
<p>Aucun de ces essais n’a rencontré d’abstention : aucun agent n’a appelé <code>compare_chunks</code>, l’outil qui s’abstient. Un test dirigé le vérifie à part : sur {n:abstain.trials} modifications où le modèle s’abstient, l’agent à qui l’on demande de comparer les deux fonctions reçoit l’abstention et sa raison, et cite cette raison dans sa réponse ({n:abstain.agent_repeated_reason}, aux deux niveaux).</p>
<p class="fine">Peu d’essais, un seul modèle d’agent : ces chiffres disent si le signal arrive jusqu’à l’agent et s’il s’en sert, pas davantage.</p>
</section>"""
        )
    return (
        """<section>
<div class="kicker">With real agents</div>
<h2>One agent, the same work, three versions of sci</h2>
<p>An agent ({n:agents.model}) gets a task in a real repository and sci’s tools. Only what sci answers changes: the deterministic v3.1, then v3.2 at depth 1 and at depth 2. {n:agents.trials} trials, run twice: {n:agents.both.trials} in all.</p>
"""
        + table(
            "Live trials",
            ("", "v3.1", "Depth 1", "Depth 2"),
            [
                ("Task tests passed", *row("both.@.passed")),
                ("Existing function reused, first run", *row("run1.@.reused")),
                ("Existing function reused, second run", *row("@.reused")),
                ("Existing function reused, both runs", *row("both.@.reused")),
                ("Duplicates left in the repository", *row("both.@.duplicates")),
                ("Trials where the agent read a probability", *row("both.@.saw_probability")),
                ("Time spent in sci per trial, median", *row("@.mcp_ms")),
            ],
        )
        + """<p>At depth 2 the search by meaning lists the existing function in {n:agents.read.search_listed} trials that have one, first or second in {n:agents.read.search_top2}. At depth 1 the agent never read a probability: run by run, counting the four runs made on earlier builds, its score is {n:agents.all.depth1.by_run} of 10 with the same answers from sci, and that of v3.1 {n:agents.all.v31.by_run}. That spread is the agent’s own variation, not sci’s doing.</p>
<p>None of these trials met an abstention: no agent called <code>compare_chunks</code>, the tool that abstains. A directed probe checks it apart: on {n:abstain.trials} changes where the model abstains, the agent asked to compare the two functions receives the abstention and its reason, and quotes that reason in its answer ({n:abstain.agent_repeated_reason}, at both depths).</p>
<p class="fine">Few trials, one agent model: these figures say whether the signal reaches the agent and whether it uses it, no more.</p>
</section>"""
    )


RESULTS_FR = (
    """<section class="hero plain"><div>
<div class="kicker">Résultats &nbsp;/&nbsp; v{n:version}</div>
<h1>Ce que les modèles ajoutent,<br><em>et ce qu’ils n’ajoutent pas</em></h1>
<p>Cinq séries de mesures, de la plus contrôlée à la plus proche de l’usage. Chaque chiffre de cette page est lu dans un rapport versionné avec le code ; rien n’est saisi à la main.</p>
</div></section>

<section>
<div class="kicker">1 · Audit</div>
<h2>La règle : battre le moteur seul, partout</h2>
<p>Les modèles ont été entraînés sur une partie des données et jugés sur une autre, tenue à l’écart. Pour être livré, un niveau doit dépasser le moteur déterministe sur chacune de ces mesures.</p>
"""
    + audit_table("fr")
    + """
<p>Fausses alertes de coût sur des fonctions déjà optimales : {n:audit.d1.false_alerts} au niveau 1, {n:audit.d2.false_alerts} au niveau 2.</p>
<div class="note"><b>À lire avec ces réserves.</b> Les paires viennent de benchmarks de clones et les fonctions coûteuses sont construites à partir de motifs connus : c’est plus facile que du code réel. La mesure « retrouvée dans les 10 premières » ne porte que sur {n:audit.recall_queries} requêtes. Le jeu d’audit a été consulté trois fois pendant la mise au point (un premier modèle de niveau 1 y a échoué et a été remplacé), ce qui l’use un peu. Un dernier jeu, dit de test, n’a jamais été ouvert.</div>
</section>

<section>
<div class="kicker">2 · Dépôts réels</div>
<h2>Sur trois dépôts Python, avec des modifications écrites par des agents</h2>
<p>sqlglot, rich et peewee, {n:bench.lines} lignes de Python. {n:bench.drafts} modifications écrites par des agents pour des tâches où une fonction du dépôt fait déjà le travail : {n:bench.duplicating} la réécrivent, {n:bench.clean} l’appellent correctement.</p>
"""
    + table(
        "« Ces deux fonctions sont-elles des doublons ? » (compare_chunks), sur les modifications qui réécrivent une fonction existante",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            ("Répond « doublon »", *by_depth("bench.d{d}.duplicating.duplicate")),
            ("Répond « pas un doublon » (à tort)", *by_depth("bench.d{d}.duplicating.not_duplicate")),
            ("Ne se prononce pas", *by_depth("bench.d{d}.duplicating.no_answer")),
            (
                "… dont : le niveau 2 s’abstient, le modèle du niveau 1 répond « doublon »",
                "",
                "",
                "{n:bench.d2.duplicating.depth1}",
            ),
            (
                "Répond « doublon » sur une modification correcte (à tort)",
                *by_depth("bench.d{d}.clean.duplicate"),
            ),
        ],
    )
    + table(
        "« Existe-t-il déjà une fonction pour ça ? » (find_existing_implementation) : rang de la fonction attendue",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            ("En première position", *by_depth("bench.d{d}.top1")),
            ("Dans les 5 premières", *by_depth("bench.d{d}.top5")),
            ("Dans les 10 premières", *by_depth("bench.d{d}.top10")),
        ],
    )
    + """
<p>Le niveau 1 ne change pas la recherche : il juge des paires, il ne cherche pas. C’est l’encodeur du niveau 2 qui retrouve une fonction par son sens.</p>
"""
    + table(
        "Même question, {n:blind.drafts} fonctions réécrites par un modèle qui n’a jamais vu l’original",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            ("En première position", *by_depth("blind.d{d}.top1")),
            ("Dans les 5 premières", *by_depth("blind.d{d}.top5")),
            ("Dans les 10 premières", *by_depth("blind.d{d}.top10")),
        ],
    )
    + table(
        "Contrôle d’une modification (check_diff)",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            (
                "Réécritures : la fonction existante est nommée comme doublon probable",
                *by_depth("bench.d{d}.named"),
            ),
            (
                "Réécritures : la fonction existante est montrée parmi les plus proches",
                *by_depth("bench.d{d}.review_names_helper"),
            ),
            ("Modifications correctes : une piste est quand même proposée", *by_depth("bench.d{d}.clean_review")),
            ("Modifications coûteuses signalées par le moteur", *by_depth("bench.d{d}.costly_flagged")),
            ("Modifications coûteuses signalées par le modèle", *by_depth("bench.d{d}.costly_ml")),
        ],
    )
    + """
<div class="note"><b>Le coût sur du code réel.</b> Sur l’audit, le modèle de coût est très bon. Sur ces modifications réelles, il ne signale presque rien de plus que le moteur. Nous le livrons parce qu’il ne se trompe pas quand il parle, mais le gain mesuré ici vient des doublons, pas du coût.</div>
</section>

<section>
<div class="kicker">3 · Relecture à la main</div>
<h2>Quand sci dit « doublon probable », a-t-il raison ?</h2>
<p>Nous avons lancé la recherche de doublons sur les trois dépôts entiers, puis lu nous-mêmes un échantillon tiré au hasard parmi les 100 premières paires annoncées pour chaque dépôt, dans le code de production.</p>
"""
    + table(
        "Paires annoncées comme doublons probables, lues une à une",
        ("", "Niveau 1", "Niveau 2"),
        [
            ("Paires lues", "{n:review.d1.production.n}", "{n:review.d2.production.n}"),
            ("Vrais doublons : même travail, à fusionner", "{n:review.d1.production.dup}", "{n:review.d2.production.dup}"),
            (
                "Proches : même forme, à regarder, pas forcément à fusionner",
                "{n:review.d1.production.near}",
                "{n:review.d2.production.near}",
            ),
            ("Sans rapport", "{n:review.d1.production.no}", "{n:review.d2.production.no}"),
            (
                "Utiles à ouvrir (doublons + proches)",
                "**{n:review.d1.production.useful_pct}**",
                "**{n:review.d2.production.useful_pct}**",
            ),
        ],
    )
    + """
<div class="note"><b>La probabilité est trop optimiste sur du code réel.</b> Le modèle a été calibré sur des clones de benchmark. Une paire annoncée à p = 0,99 dans un vrai dépôt est le plus souvent « proche », pas « identique ». Lisez-la comme « à ouvrir », pas comme « à supprimer ». C’est aussi pourquoi elle ne peut jamais faire échouer un contrôle. La relecture a été faite de notre côté, avec un assistant IA, pas par un tiers.</div>
</section>
"""
    + agents_section("fr")
    + field_section("fr")
    + """
<section>
<div class="kicker">Limites</div>
<h2>Ce que cette version ne fait pas</h2>
<ul class="plain">
<li><b>Python seulement pour les modèles.</b> Le moteur déterministe couvre aussi TypeScript, JavaScript, Go et Rust ; les modèles appris ne jugent que des fonctions Python.</li>
<li><b>Des copies, pas des intentions.</b> Le modèle de paires reconnaît bien une fonction recopiée puis modifiée. Deux écritures indépendantes du même besoin lui échappent souvent ; c’est la recherche par le sens du niveau 2 qui les rapproche.</li>
<li><b>Le niveau 2 demande de la patience une fois.</b> Encoder un dépôt prend {n:index.d2.cores8} pour 100 000 lignes sur 8 cœurs dédiés, et {n:index.d2.shared} sur notre petit serveur partagé à 4 cœurs ; un code très dense en fonctions y dépasse les dix minutes ({n:index.d2.shared.peewee} pour peewee). Ensuite seules les fonctions modifiées sont réencodées.</li>
<li><b>Les analyses de dépôt entier consomment de la mémoire.</b> Jusqu’à {n:memory.scan_d2} au niveau 2 sur {n:memory.lines} lignes. En session normale, le serveur reste sous {n:latency.d2.memory}.</li>
<li><b>Les alertes de coût sont le côté faible.</b> Les règles reconnaissent une forme sans connaître la taille des données : sur de petits dépôts, aucune des {n:field.costly.read} alertes lues ne méritait d’être signalée à un mainteneur.</li>
<li><b>Petits échantillons.</b> Trois dépôts, quelques dizaines de modifications : assez pour voir le sens de l’effet, pas pour un chiffre à la décimale.</li>
<li><b>Mesuré sur Linux.</b> Les chiffres viennent d’un binaire construit sur notre serveur. Celui que vous téléchargez est construit par GitHub à partir des mêmes sources : sa version Linux x86_64, rejouée sur les modifications écrites par des agents et sur la recherche à l’aveugle, donne les mêmes réponses ({n:released.bench.same} modifications et {n:released.blind.same} recherches identiques). Les versions macOS démarrent et indexent un dépôt ; celle pour Apple silicon a aussi rendu le même verdict que Linux sur une pull request, par l’action GitHub. Rien d’autre n’a été mesuré dessus.</li>
</ul>
</section>"""
)

RESULTS_EN = (
    """<section class="hero plain"><div>
<div class="kicker">Results &nbsp;/&nbsp; v{n:version}</div>
<h1>What the models add,<br><em>and what they do not</em></h1>
<p>Five sets of measurements, from the most controlled to the closest to real use. Every figure on this page is read from a report versioned with the code; nothing is typed by hand.</p>
</div></section>

<section>
<div class="kicker">1 · Audit</div>
<h2>The rule: beat the engine alone, everywhere</h2>
<p>The models were trained on one part of the data and judged on another, held out. To ship, a depth must exceed the deterministic engine on each of these measures.</p>
"""
    + audit_table("en")
    + """
<p>False cost alerts on already optimal functions: {n:audit.d1.false_alerts} at depth 1, {n:audit.d2.false_alerts} at depth 2.</p>
<div class="note"><b>Read with these caveats.</b> The pairs come from clone benchmarks and the costly functions are built from known patterns: easier than real code. “Found in the first 10” rests on {n:audit.recall_queries} queries only. The audit set was looked at three times during development (a first depth-1 model failed on it and was replaced), which wears it a little. A last set, the test set, was never opened.</div>
</section>

<section>
<div class="kicker">2 · Real repositories</div>
<h2>On three Python repositories, with changes written by agents</h2>
<p>sqlglot, rich and peewee, {n:bench.lines} lines of Python. {n:bench.drafts} changes written by agents for tasks where a function of the repository already does the job: {n:bench.duplicating} rewrite it, {n:bench.clean} call it as they should.</p>
"""
    + table(
        "“Are these two functions duplicates?” (compare_chunks), on the changes that rewrite an existing function",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("Answers “duplicate”", *by_depth("bench.d{d}.duplicating.duplicate")),
            ("Answers “not a duplicate” (wrongly)", *by_depth("bench.d{d}.duplicating.not_duplicate")),
            ("Gives no answer", *by_depth("bench.d{d}.duplicating.no_answer")),
            (
                "… of which: depth 2 abstains, the depth-1 model answers “duplicate”",
                "",
                "",
                "{n:bench.d2.duplicating.depth1}",
            ),
            ("Answers “duplicate” on a correct change (wrongly)", *by_depth("bench.d{d}.clean.duplicate")),
        ],
    )
    + table(
        "“Is there already a function for this?” (find_existing_implementation): rank of the expected function",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("First", *by_depth("bench.d{d}.top1")),
            ("In the first 5", *by_depth("bench.d{d}.top5")),
            ("In the first 10", *by_depth("bench.d{d}.top10")),
        ],
    )
    + """
<p>Depth 1 does not change search: it judges pairs, it does not look for them. The encoder of depth 2 is what finds a function by its meaning.</p>
"""
    + table(
        "Same question, {n:blind.drafts} functions rewritten by a model that never saw the original",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("First", *by_depth("blind.d{d}.top1")),
            ("In the first 5", *by_depth("blind.d{d}.top5")),
            ("In the first 10", *by_depth("blind.d{d}.top10")),
        ],
    )
    + table(
        "Checking a change (check_diff)",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("Rewrites: the existing function is named as a probable duplicate", *by_depth("bench.d{d}.named")),
            (
                "Rewrites: the existing function is shown among the nearest",
                *by_depth("bench.d{d}.review_names_helper"),
            ),
            ("Correct changes: a lead is offered all the same", *by_depth("bench.d{d}.clean_review")),
            ("Costly changes flagged by the engine", *by_depth("bench.d{d}.costly_flagged")),
            ("Costly changes flagged by the model", *by_depth("bench.d{d}.costly_ml")),
        ],
    )
    + """
<div class="note"><b>Cost on real code.</b> On the audit the cost model is very good. On these real changes it flags almost nothing beyond the engine. We ship it because it is not wrong when it speaks, but the gain measured here comes from duplicates, not from cost.</div>
</section>

<section>
<div class="kicker">3 · Read by hand</div>
<h2>When sci says “probable duplicate”, is it right?</h2>
<p>We ran the duplicate search over the three whole repositories, then read ourselves a sample drawn at random from the first 100 pairs announced for each repository, in production code.</p>
"""
    + table(
        "Pairs announced as probable duplicates, read one by one",
        ("", "Depth 1", "Depth 2"),
        [
            ("Pairs read", "{n:review.d1.production.n}", "{n:review.d2.production.n}"),
            ("True duplicates: same job, to merge", "{n:review.d1.production.dup}", "{n:review.d2.production.dup}"),
            (
                "Near: same shape, worth a look, not always worth merging",
                "{n:review.d1.production.near}",
                "{n:review.d2.production.near}",
            ),
            ("Unrelated", "{n:review.d1.production.no}", "{n:review.d2.production.no}"),
            (
                "Worth opening (duplicates + near)",
                "**{n:review.d1.production.useful_pct}**",
                "**{n:review.d2.production.useful_pct}**",
            ),
        ],
    )
    + """
<div class="note"><b>The probability is too optimistic on real code.</b> The model was calibrated on benchmark clones. A pair announced at p = 0.99 in a real repository is most often “near”, not “identical”. Read it as “open this”, not as “delete this”. It is also why it can never fail a check. The reading was done on our side, with an AI assistant, not by a third party.</div>
</section>
"""
    + agents_section("en")
    + field_section("en")
    + """
<section>
<div class="kicker">Limits</div>
<h2>What this version does not do</h2>
<ul class="plain">
<li><b>Python only for the models.</b> The deterministic engine also covers TypeScript, JavaScript, Go and Rust; the learned models judge Python functions only.</li>
<li><b>Copies, not intentions.</b> The pair model is good at a function copied then edited. Two independent writings of the same need often escape it; the meaning-based search of depth 2 is what brings them together.</li>
<li><b>Depth 2 asks for patience once.</b> Encoding a repository takes {n:index.d2.cores8} per 100,000 lines on 8 dedicated cores, and {n:index.d2.shared} on our small shared 4-core server; code very dense in functions goes past ten minutes there ({n:index.d2.shared.peewee} for peewee). After that only changed functions are encoded again.</li>
<li><b>Whole-repository scans use memory.</b> Up to {n:memory.scan_d2} at depth 2 on {n:memory.lines} lines. In a normal session the server stays under {n:latency.d2.memory}.</li>
<li><b>Cost alerts are the weak side.</b> The rules match a shape without knowing the size of the data: on small repositories, none of the {n:field.costly.read} alerts read was worth reporting to a maintainer.</li>
<li><b>Small samples.</b> Three repositories, a few dozen changes: enough to see which way the effect goes, not for a figure to the decimal.</li>
<li><b>Measured on Linux.</b> The figures come from an executable built on our server. The one you download is built by GitHub from the same sources: its x86_64 Linux version, given the agent-written changes and the blind search again, returns the same answers ({n:released.bench.same} changes and {n:released.blind.same} searches identical). The macOS versions start and index a repository; the Apple silicon one also returned the same verdict as Linux on a pull request, through the GitHub Action. Nothing else was measured on them.</li>
</ul>
</section>"""
)

DEPTH_FR = (
    """<section class="hero plain"><div>
<div class="kicker">Profondeur &nbsp;/&nbsp; le paramètre <code>depth</code></div>
<h1>Combien de temps<br><em>l’agent peut-il attendre ?</em></h1>
<p>Chaque outil de sci accepte un paramètre <code>depth</code>. Plus il est haut, plus sci mobilise de modèles, plus la réponse est riche, et plus elle coûte en temps et en mémoire. Le verdict, lui, ne change jamais avec la profondeur.</p>
</div></section>

<section>
"""
    + levels("fr")
    + table(
        "Ce que chaque niveau coûte",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            ("À télécharger", "rien", "{n:size.models_depth1}", "{n:size.models_depth2}"),
            ("Après une modification : mise à jour, recherche, contrôle", *by_depth("latency.d{d}.edit")),
            ("Idem, 9 fois sur 10 sous", *by_depth("latency.d{d}.edit_p90")),
            ("Première modification de la session", *by_depth("latency.d{d}.first")),
            ("Mémoire du serveur en session", *by_depth("latency.d{d}.memory")),
            (
                "Premier index, pour 100 000 lignes",
                "{n:bench.index_100k}",
                "{n:bench.index_100k}",
                "{n:index.d2.shared} sur un serveur partagé à 4 cœurs, {n:index.d2.cores8} sur 8 cœurs dédiés",
            ),
            (
                "Recherche de doublons sur {n:memory.lines} lignes : mémoire",
                "{n:memory.scan_d0}",
                "{n:memory.scan_d1}",
                "{n:memory.scan_d2}",
            ),
        ],
    )
    + table(
        "Ce que chaque niveau rapporte",
        ("", "Niveau 0", "Niveau 1", "Niveau 2"),
        [
            ("Réécritures reconnues comme doublons", *by_depth("bench.d{d}.duplicating.duplicate")),
            ("Fonction réécrite à l’aveugle retrouvée dans les 10 premières", *by_depth("blind.d{d}.top10")),
            ("Doublons, F1 strict sur l’audit", *by_depth_audit("strict_f1")),
            ("Doublons réécrits, F1 sur l’audit", *by_depth_audit("type34_f1")),
        ],
    )
    + """
<p>Au niveau 2, l’index lit les {n:index.d2.head} premiers jetons de chaque fonction pour la classer ; les probabilités, elles, lisent la fonction entière. C’est ce réglage qui garde le premier index sous dix minutes sur un petit serveur. Son prix porte sur les fonctions plus longues ({n:head.128.longer_pct} de celles de nos dépôts de test) : la phrase d’avis d’une vérification nomme moins souvent la fonction existante ({n:head.128.sentence} brouillons, contre {n:head.256.sentence} avec 256 jetons). Sur une machine dont les cœurs ne sont pas partagés, <code>SCI_HEAD_TOKENS=256</code> tient dans la limite ({n:index.d2.256.cores4} pour 100 000 lignes sur 4 cœurs dédiés) et c’est le meilleur réglage.</p>
<p class="fine">Temps mesurés avec un serveur MCP déjà lancé, comme le vit un agent, sur un serveur partagé à 4 cœurs. Détail et réserves sur la page <a href="{to:results}">Résultats</a>.</p>
</section>

<section>
<div class="kicker">Choisir</div>
<h2>Quel niveau, quand</h2>
<div class="grid">
<div class="card"><h3>Niveau 0</h3><p>En intégration continue, quand seul le verdict compte, ou sur une machine où l’on ne veut rien télécharger.</p></div>
<div class="card"><h3>Niveau 1</h3><p>Pendant que l’agent écrit. Presque gratuit, et il transforme un « indéterminé » en « doublon probable, p = 0,97, ouvrez ces deux fonctions ».</p></div>
<div class="card"><h3>Niveau 2</h3><p>Avant d’écrire une nouvelle fonction, ou en revue de code. L’agent attend un peu, et retrouve ce qui existe même sous un autre nom. Pour l’audit d’un grand dépôt entier, le niveau 1 va au bout plus vite.</p></div>
</div>
</section>

<section>
<div class="kicker">Régler</div>
<h2>Trois façons de fixer la profondeur</h2>
<ol class="steps">
<li><h3>Par appel</h3><p>L’agent passe <code>depth</code> à l’outil. C’est ce qui l’emporte.</p>
<pre>{"repo": ".", "head": "WORKTREE", "depth": 2}</pre></li>
<li><h3>Par machine</h3><p>La variable <code>SCI_DEPTH</code> donne la valeur par défaut. <code>sci init --depth 2</code> l’écrit dans la configuration de votre agent.</p>
<pre>sci init --client claude --depth 2</pre></li>
<li><h3>Par dépôt</h3><p>Dans <code>.sci-gate.toml</code>, <code>max_depth</code> plafonne ce que n’importe quel appel peut demander, par exemple en intégration continue.</p>
<pre>max_depth = 1</pre></li>
</ol>
<p>Sans réglage, sci utilise le niveau 1 si les modèles sont installés, le niveau 0 sinon. Si un niveau demandé n’est pas disponible, sci répond au niveau inférieur et le dit dans <code>data.ml.depth.note</code> : la réponse ne manque jamais.</p>
</section>

<section>
<div class="kicker">Sous le capot</div>
<h2>Ce qui tourne à chaque niveau</h2>
<div class="two">
<div class="card"><h3>Niveau 1 : des réseaux qui lisent des mesures</h3><p>Le moteur aligne deux fonctions et en tire quelques centaines de mesures : opérations communes, ordre, noms partagés, forme du flot de contrôle. De petits réseaux transforment ces mesures en probabilité. Ils ne lisent pas le texte du code : c’est pour cela qu’ils répondent en quelques millisecondes.</p></div>
<div class="card"><h3>Niveau 2 : un encodeur de code</h3><p>CodeRankEmbed, un modèle ouvert sous licence MIT, transforme chaque fonction en vecteur. Deux fonctions qui font la même chose ont des vecteurs proches, quels que soient leurs noms. sci l’exécute sur le processeur, garde les vecteurs en cache, et ne réencode que ce qui change.</p></div>
</div>
</section>"""
)

DEPTH_EN = (
    """<section class="hero plain"><div>
<div class="kicker">Depth &nbsp;/&nbsp; the <code>depth</code> parameter</div>
<h1>How long can<br><em>the agent wait?</em></h1>
<p>Every sci tool accepts a <code>depth</code> parameter. The higher it is, the more models sci brings in, the richer the answer, and the more it costs in time and memory. The verdict never changes with depth.</p>
</div></section>

<section>
"""
    + levels("en")
    + table(
        "What each depth costs",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("To download", "nothing", "{n:size.models_depth1}", "{n:size.models_depth2}"),
            ("After an edit: update, search, check", *by_depth("latency.d{d}.edit")),
            ("Same, 9 times out of 10 under", *by_depth("latency.d{d}.edit_p90")),
            ("First edit of the session", *by_depth("latency.d{d}.first")),
            ("Server memory in a session", *by_depth("latency.d{d}.memory")),
            (
                "First index, per 100,000 lines",
                "{n:bench.index_100k}",
                "{n:bench.index_100k}",
                "{n:index.d2.shared} on a shared 4-core server, {n:index.d2.cores8} on 8 dedicated cores",
            ),
            (
                "Duplicate search over {n:memory.lines} lines: memory",
                "{n:memory.scan_d0}",
                "{n:memory.scan_d1}",
                "{n:memory.scan_d2}",
            ),
        ],
    )
    + table(
        "What each depth buys",
        ("", "Depth 0", "Depth 1", "Depth 2"),
        [
            ("Rewrites recognised as duplicates", *by_depth("bench.d{d}.duplicating.duplicate")),
            ("Function rewritten blind and found in the first 10", *by_depth("blind.d{d}.top10")),
            ("Duplicates, strict F1 on the audit", *by_depth_audit("strict_f1")),
            ("Rewritten duplicates, F1 on the audit", *by_depth_audit("type34_f1")),
        ],
    )
    + """
<p>At depth 2 the index reads the first {n:index.d2.head} tokens of each function to rank it; the probabilities read the whole function. That setting is what keeps the first index under ten minutes on a small server. Its price falls on the longer functions ({n:head.128.longer_pct} of those in our test repositories): the one sentence of advice a check gives names the existing function less often ({n:head.128.sentence} drafts, against {n:head.256.sentence} with 256 tokens). On a machine whose cores are not shared, <code>SCI_HEAD_TOKENS=256</code> fits in the limit ({n:index.d2.256.cores4} per 100,000 lines on 4 dedicated cores) and is the better setting.</p>
<p class="fine">Times measured with an MCP server already running, as an agent lives it, on a shared 4-core server. Detail and caveats on the <a href="{to:results}">Results</a> page.</p>
</section>

<section>
<div class="kicker">Choosing</div>
<h2>Which depth, when</h2>
<div class="grid">
<div class="card"><h3>Depth 0</h3><p>In continuous integration, when only the verdict matters, or on a machine where nothing should be downloaded.</p></div>
<div class="card"><h3>Depth 1</h3><p>While the agent writes. Almost free, and it turns an “unknown” into “probable duplicate, p = 0.97, open these two functions”.</p></div>
<div class="card"><h3>Depth 2</h3><p>Before writing a new function, or in code review. The agent waits a little, and finds what exists even under another name. For an audit of a large repository as a whole, depth 1 gets to the end sooner.</p></div>
</div>
</section>

<section>
<div class="kicker">Setting it</div>
<h2>Three ways to set the depth</h2>
<ol class="steps">
<li><h3>Per call</h3><p>The agent passes <code>depth</code> to the tool. This wins.</p>
<pre>{"repo": ".", "head": "WORKTREE", "depth": 2}</pre></li>
<li><h3>Per machine</h3><p>The <code>SCI_DEPTH</code> variable gives the default. <code>sci init --depth 2</code> writes it into your agent’s configuration.</p>
<pre>sci init --client claude --depth 2</pre></li>
<li><h3>Per repository</h3><p>In <code>.sci-gate.toml</code>, <code>max_depth</code> caps what any call may ask for, in continuous integration for example.</p>
<pre>max_depth = 1</pre></li>
</ol>
<p>With nothing set, sci uses depth 1 if the models are installed and depth 0 otherwise. If a requested depth is not available, sci answers at the depth below and says so in <code>data.ml.depth.note</code>: the answer is never missing.</p>
</section>

<section>
<div class="kicker">Under the hood</div>
<h2>What runs at each depth</h2>
<div class="two">
<div class="card"><h3>Depth 1: networks that read measurements</h3><p>The engine aligns two functions and draws a few hundred measurements from them: shared operations, order, shared names, shape of the control flow. Small networks turn these into a probability. They do not read the text of the code, which is why they answer in a few milliseconds.</p></div>
<div class="card"><h3>Depth 2: a code encoder</h3><p>CodeRankEmbed, an open model under the MIT licence, turns each function into a vector. Two functions that do the same thing have close vectors, whatever their names. sci runs it on the processor, caches the vectors, and encodes again only what changes.</p></div>
</div>
</section>"""
)


def install_table(lang: str) -> str:
    """Seconds of the installation run from the published files, one row per repository."""
    fr = lang == "fr"
    return table(
        "L’installation suivie pour de vrai, sur notre serveur" if fr else "The installation followed for real, on our server",
        ("Dépôt", "Lignes de Python", "Installation", "<code>sci init</code>, index compris", "Première réponse", "Total")
        if fr
        else ("Repository", "Lines of Python", "Install", "<code>sci init</code>, index included", "First answer", "Total"),
        [
            (
                repo,
                f"{{n:install.{repo}.lines}}",
                *(f"{{n:install.online.{repo}.{key}}}" for key in ("install", "connect", "first")),
                f"**{{n:install.online.{repo}.total}}**",
            )
            for repo in ("rich", "peewee", "sqlglot")
        ],
    )


# Shown on the Install pages by `build.py --before-release`, while the release files are not online.
BEFORE_RELEASE = {
    "fr": """<div class="note"><b>La version {n:version} n’est pas encore téléchargeable.</b> Les fichiers d’installation seront ouverts à la publication du dépôt. D’ici là, cette page décrit l’installation telle qu’elle fonctionnera, et la commande ci-dessous s’arrête sans rien installer.</div>
""",
    "en": """<div class="note"><b>Version {n:version} cannot be downloaded yet.</b> The installation files will be opened when the repository is published. Until then this page describes the installation as it will work, and the command below stops without installing anything.</div>
""",
}

# Shown in their place once the release is online.
AFTER_RELEASE = {
    "fr": """<p>Le code source, les versions et leurs empreintes sont sur <a href="https://github.com/spreadzenox/semantic-codequal-mcp">GitHub</a>, sous licence MIT ou Apache-2.0.</p>
""",
    "en": """<p>The source code, the releases and their digests are on <a href="https://github.com/spreadzenox/semantic-codequal-mcp">GitHub</a>, under the MIT or Apache-2.0 licence.</p>
""",
}

INSTALL_FR = """<section class="hero plain"><div>
<div class="kicker">Installation &nbsp;/&nbsp; deux minutes</div>
<h1>Un programme, <em>une commande</em></h1>
<p>sci est un seul exécutable, sans dépendance. Il tourne sur Linux et macOS, sur votre machine, et parle à votre agent par le protocole MCP.</p>
{release:note}</div></section>

<section>
<ol class="steps">
<li><h3>Installer sci et les modèles du niveau 1</h3>
<pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh</pre>
<p>Le script télécharge l’exécutable ({n:install.archive}, {n:size.binary_ml} une fois décompressé) et les petits modèles ({n:size.models_depth1}), vérifie leurs empreintes, et les place dans <code>~/.local/bin</code> et <code>~/.local/share/sci</code>. Lisez-le d’abord si vous préférez : <a href="/install.sh">install.sh</a>.</p></li>
<li><h3>Brancher votre agent</h3>
<pre>cd votre-depot
sci init --client claude     # ou codex, cursor, opencode</pre>
<p>Cette commande ajoute sci à la configuration MCP de l’agent pour ce dépôt, écrit le fichier de règles <code>.sci-gate.toml</code> et construit l’index : {n:install.sqlglot.connect} pour les {n:install.sqlglot.lines} lignes de sqlglot sur notre serveur. Avec <code>--dry-run</code>, elle montre ce qu’elle écrirait sans rien toucher.</p></li>
<li><h3>Vérifier</h3>
<pre>sci models status</pre>
<p>La commande dit quels niveaux sont disponibles. Lancez ensuite votre agent dans le dépôt : à la connexion, sci lui dit quand appeler quel outil.</p></li>
</ol>
</section>

<section>
<div class="kicker">Mesuré</div>
<h2>Combien de temps cela prend</h2>
<p>Nous avons suivi ces trois étapes sur notre serveur, dans un dossier personnel vide, avec la commande telle qu’elle est imprimée plus haut, téléchargements compris. Du lancement de la commande d’installation à la première réponse reçue par l’agent :</p>
{install:table}
<p>Notre serveur télécharge à la vitesse d’un centre de données ; ailleurs, il faut compter le temps de recevoir {n:install.download}. Avant la publication, les mêmes étapes sans aucun téléchargement avaient pris {n:install.sqlglot.total} sur le plus gros des trois dépôts : les deux minutes du titre tiennent donc dès que la connexion dépasse {n:install.min_mbit} Mbit/s.</p>
<p>Le même script joue ensuite les premiers jours d’un agent, par le serveur MCP : une recherche avant d’écrire, une vérification après avoir écrit un doublon, les mêmes appels après un commit, puis une nouvelle session. L’index construit par <code>sci init</code> continue de servir : sci relit seulement les fichiers qui ont changé depuis. Sur les {n:install.calls} appels de ces trois dépôts, le plus lent a pris {n:install.slowest_call}, et le plus lent juste après un commit {n:install.slowest_after_commit}. Après un gros changement de branche, <code>sci index</code> remet l’index à jour ({n:install.sqlglot.refresh} sur sqlglot).</p>
<p class="fine">Ces derniers chiffres viennent de la répétition faite avant la publication, sur le binaire mesuré ; rejoués avec le binaire publié, les mêmes appels ont pris au plus {n:install.online.slowest_call}. Le script est dans le dépôt : <code>release/v3.2/rehearse_install.py</code>.</p>
</section>

<section>
<div class="kicker">Options</div>
<h2>Selon ce que vous voulez</h2>
<div class="grid">
<div class="card"><h3>Le niveau 2</h3><p>Ajoute l’encodeur de code ({n:size.models_depth2}).</p><pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 2</pre><p>Ou plus tard : <code>sci models install --depth 2</code>. Puis, dans le dépôt, <code>sci index --depth 2</code> encode chaque fonction une fois : {n:index.d2.shared} pour 100 000 lignes sur notre serveur, et la commande reprend où elle s’est arrêtée.</p></div>
<div class="card"><h3>Sans aucun modèle</h3><p>Le moteur déterministe seul, rien d’autre à télécharger.</p><pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 0</pre></div>
<div class="card"><h3>Hors ligne</h3><p>Copiez l’exécutable et les archives sur la machine, puis :</p><pre>sh install.sh --from ./dossier</pre><p>Aucun accès réseau, mêmes vérifications d’empreinte.</p></div>
</div>
</section>

<section>
<div class="kicker">Ensuite</div>
<h2>Ce que l’agent fait avec</h2>
<ul class="plain">
<li>Avant d’écrire une fonction, il demande <code>find_existing_implementation</code> : « existe-t-il déjà quelque chose pour ça ? »</li>
<li>Après une modification, il demande <code>check_diff</code> : verdict, doublons prouvés ou probables, coût ajouté.</li>
<li>En cas de doute sur deux fonctions, <code>compare_chunks</code> donne une preuve ou une probabilité.</li>
<li>Pour un état des lieux, <code>scan_repo</code> et <code>find_duplicates</code> parcourent tout le dépôt.</li>
</ul>
<p>Le paramètre <code>depth</code> règle l’effort de chacun de ces appels : <a href="{to:depth}">voir la page Profondeur</a>.</p>
<p class="fine">Désinstaller : supprimez <code>~/.local/bin/sci</code> et <code>~/.local/share/sci</code>, puis l’entrée <code>sci</code> de la configuration MCP de votre agent. L’index de chaque dépôt vit dans son dossier <code>.git</code>, sous <code>sci-v1</code>.</p>
</section>"""

INSTALL_EN = """<section class="hero plain"><div>
<div class="kicker">Install &nbsp;/&nbsp; two minutes</div>
<h1>One program, <em>one command</em></h1>
<p>sci is a single executable with no dependency. It runs on Linux and macOS, on your machine, and talks to your agent over the MCP protocol.</p>
{release:note}</div></section>

<section>
<ol class="steps">
<li><h3>Install sci and the depth-1 models</h3>
<pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh</pre>
<p>The script downloads the executable ({n:install.archive}, {n:size.binary_ml} once unpacked) and the small models ({n:size.models_depth1}), checks their digests, and puts them in <code>~/.local/bin</code> and <code>~/.local/share/sci</code>. Read it first if you prefer: <a href="/install.sh">install.sh</a>.</p></li>
<li><h3>Connect your agent</h3>
<pre>cd your-repository
sci init --client claude     # or codex, cursor, opencode</pre>
<p>This adds sci to the agent’s MCP configuration for this repository, writes the rules file <code>.sci-gate.toml</code> and builds the index: {n:install.sqlglot.connect} for the {n:install.sqlglot.lines} lines of sqlglot on our server. With <code>--dry-run</code> it shows what it would write and touches nothing.</p></li>
<li><h3>Check</h3>
<pre>sci models status</pre>
<p>It says which depths are available. Then start your agent in the repository: when it connects, sci tells it when to call which tool.</p></li>
</ol>
</section>

<section>
<div class="kicker">Measured</div>
<h2>How long it takes</h2>
<p>We followed these three steps on our server, in an empty home directory, with the command as it is printed above, downloads included. From the start of the install command to the first answer the agent receives:</p>
{install:table}
<p>Our server downloads at datacentre speed; elsewhere, add the time to fetch {n:install.download}. Before the release, the same steps with no download at all had taken {n:install.sqlglot.total} on the largest of the three repositories: the two minutes of the title therefore hold on any connection faster than {n:install.min_mbit} Mbit/s.</p>
<p>The same script then plays an agent’s first days, through the MCP server: a search before writing, a check after writing a duplicate, the same calls after a commit, then a new session. The index built by <code>sci init</code> keeps serving: sci reads again only the files that changed since. Of the {n:install.calls} calls on these three repositories, the slowest took {n:install.slowest_call}, and the slowest right after a commit {n:install.slowest_after_commit}. After a large branch switch, <code>sci index</code> brings the index up to date ({n:install.sqlglot.refresh} on sqlglot).</p>
<p class="fine">These last figures come from the rehearsal made before the release, on the measured build; played again with the released executable, the same calls took {n:install.online.slowest_call} at most. The script is in the repository: <code>release/v3.2/rehearse_install.py</code>.</p>
</section>

<section>
<div class="kicker">Options</div>
<h2>Depending on what you want</h2>
<div class="grid">
<div class="card"><h3>Depth 2</h3><p>Adds the code encoder ({n:size.models_depth2}).</p><pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 2</pre><p>Or later: <code>sci models install --depth 2</code>. Then, in the repository, <code>sci index --depth 2</code> encodes every function once: {n:index.d2.shared} per 100,000 lines on our server, and the command resumes where it stopped.</p></div>
<div class="card"><h3>No model at all</h3><p>The deterministic engine alone, nothing else to download.</p><pre>curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 0</pre></div>
<div class="card"><h3>Offline</h3><p>Copy the executable and the archives to the machine, then:</p><pre>sh install.sh --from ./folder</pre><p>No network access, same digest checks.</p></div>
</div>
</section>

<section>
<div class="kicker">Then</div>
<h2>What the agent does with it</h2>
<ul class="plain">
<li>Before writing a function, it asks <code>find_existing_implementation</code>: “is there already something for this?”</li>
<li>After an edit, it asks <code>check_diff</code>: verdict, proved or probable duplicates, added cost.</li>
<li>When in doubt about two functions, <code>compare_chunks</code> gives a proof or a probability.</li>
<li>For a survey, <code>scan_repo</code> and <code>find_duplicates</code> go through the whole repository.</li>
</ul>
<p>The <code>depth</code> parameter sets the effort of each of these calls: <a href="{to:depth}">see the Depth page</a>.</p>
<p class="fine">To uninstall: delete <code>~/.local/bin/sci</code> and <code>~/.local/share/sci</code>, then the <code>sci</code> entry of your agent’s MCP configuration. Each repository’s index lives in its <code>.git</code> folder, under <code>sci-v1</code>.</p>
</section>"""

PAGES = {
    "home": {
        "fr": {
            "title": "sci — votre agent sait-il ce qui existe déjà ?",
            "description": "sci aide les agents de code à retrouver ce qui existe et à mesurer ce qu’un changement coûte. Moteur déterministe et modèles appris, en local.",
            "body": HOME_FR,
        },
        "en": {
            "title": "sci — does your agent know what already exists?",
            "description": "sci helps coding agents find what already exists and measure what a change costs. Deterministic engine and learned models, locally.",
            "body": HOME_EN,
        },
    },
    "results": {
        "fr": {
            "title": "Résultats — sci",
            "description": "Ce que les modèles appris ajoutent au moteur déterministe de sci : audit, dépôts réels, relecture à la main, limites.",
            "body": RESULTS_FR,
        },
        "en": {
            "title": "Results — sci",
            "description": "What the learned models add to sci’s deterministic engine: audit, real repositories, pairs read by hand, limits.",
            "body": RESULTS_EN,
        },
    },
    "depth": {
        "fr": {
            "title": "Profondeur — sci",
            "description": "Le paramètre depth de sci : ce que chaque niveau coûte en temps et en mémoire, et ce qu’il rapporte.",
            "body": DEPTH_FR,
        },
        "en": {
            "title": "Depth — sci",
            "description": "sci’s depth parameter: what each level costs in time and memory, and what it buys.",
            "body": DEPTH_EN,
        },
    },
    "install": {
        "fr": {
            "title": "Installation — sci",
            "description": "Installer sci en deux minutes : un exécutable, une commande, et votre agent branché par MCP.",
            "body": INSTALL_FR.replace("{install:table}", install_table("fr")),
        },
        "en": {
            "title": "Install — sci",
            "description": "Install sci in two minutes: one executable, one command, and your agent connected over MCP.",
            "body": INSTALL_EN.replace("{install:table}", install_table("en")),
        },
    },
}
