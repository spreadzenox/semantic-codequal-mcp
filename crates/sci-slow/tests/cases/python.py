import re
from app.models import Author


def yes_seen_list(records):
    seen = []
    out = []
    for record in records:
        if record.id not in seen:
            seen.append(record.id)
            out.append(record)
    return out


def yes_membership_of_a_param(users, banned: list):
    kept = []
    for user in users:
        if user.email not in banned:
            kept.append(user)
    return kept


def yes_queue(nodes, root):
    queue = list(nodes)
    order = []
    while queue:
        node = queue.pop(0)
        order.append(node)
    return order


def yes_join(orders, customers):
    out = []
    for order in orders:
        customer = next((c for c in customers if c.id == order.customer_id), None)
        out.append((order, customer))
    return out


def yes_copy(rows):
    out = []
    for row in rows:
        out = out + [row.name]
    return out


def yes_total(rows):
    out = []
    for row in rows:
        out.append(row / sum(rows))
    return out


def yes_query(posts):
    out = []
    for post in posts:
        author = Author.objects.get(pk=post.author_id)
        out.append(author.name)
    return out


# The list is written in the source.
def no_constant_list(users):
    kept = []
    for user in users:
        if user.role in ["admin", "owner"]:
            kept.append(user)
    return kept


# A set already.
def no_set(records):
    seen = set()
    for record in records:
        if record.id not in seen:
            seen.add(record.id)
    return seen


# The loop goes over a handful.
def no_few(options, names: list):
    out = []
    for option in options:
        if option.name in names:
            out.append(option)
    return out


# The search ends the loop: it runs once.
def no_leaves(rows, wanted: list):
    for row in rows:
        if row.bad:
            if row.id in wanted:
                return row
            return None
    return None


# The list changes in a way a set would not follow.
def no_changed(rows):
    window = []
    out = []
    for row in rows:
        if row.id in window:
            out.append(row)
        window.append(row.id)
        if len(window) > 10:
            window.pop(0)
    return out


# The copy is what the code wants: each step is kept.
def no_history(rows):
    acc = []
    history = []
    for row in rows:
        acc = acc + [row]
        history.append(acc)
    return history


# The list is changed inside the loop.
def no_total_changes(rows):
    out = []
    for row in list(rows):
        rows.append(row)
        out.append(sum(rows))
    return out


def yes_commits(rows, session):
    for row in rows:
        session.add(row)
        session.commit()


# One commit per thousand rows: it was thought of.
def no_batches(batches, session):
    for batch in batches:
        session.add_all(batch)
        session.commit()


class Book(models.Model):
    author = models.ForeignKey("Author", on_delete=models.CASCADE)
    title = models.CharField(max_length=80)


def yes_relation():
    out = []
    for book in Book.objects.filter(printed=True):
        out.append(book.author.name)
    return out


# Loaded with the books.
def no_relation():
    out = []
    for book in Book.objects.select_related("author"):
        out.append(book.author.name)
    return out


# The same query for all: nothing to gather, the database keeps it.
def no_same_query(posts, me):
    out = []
    for post in posts:
        out.append((post, Author.objects.get(pk=me)))
    return out


# The data comes from a file: thousands of rows.
def job(path):
    data = json.load(open(path))
    yes_seen_list(data)
    yes_membership_of_a_param(data, data)
    yes_queue(data, None)
    yes_join(data, data)
    yes_copy(data)
    yes_total(data)
    no_constant_list(data)
    no_set(data)
    no_leaves(data, data)
    no_changed(data)
    no_history(data)
    no_total_changes(data)
