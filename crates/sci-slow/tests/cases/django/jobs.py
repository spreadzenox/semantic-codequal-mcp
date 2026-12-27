from app.models import Check, Project, project_by_name


def yes_hung():
    return [(p.name, p.check_set.filter(up=True).count()) for p in Project.objects.filter(name="x")]


def yes_method():
    return [c.last_ping() for c in Check.objects.all()]


def yes_property():
    return [c.ping_total for c in Check.objects.all()]


def yes_other_file(names, rows):
    out = []
    for row in rows:
        out.append(project_by_name(row.name))
    return out


def yes_relation_reached():
    out = []
    for p in Project.objects.all():
        for c in p.check_set.all():
            out.append(c.project.name)
    return out


def no_cached():
    return [c.cached_ping() for c in Check.objects.all()]


def no_annotated():
    checks = Check.objects.all().annotate(up_total=Count("pings"))
    return [c.up_total for c in checks]


def no_same_key(rows, name):
    out = []
    for row in rows:
        out.append((row, project_by_name(name)))
    return out


def no_other_model(rows):
    return [r.ping_total for r in Project.objects.all()]
