from app.models import Account, Author, Post


def yes_whole_table():
    out = []
    for post in Post.objects.all():
        author = Author.objects.get(pk=post.author_id)
        out.append(author.name)
    return out


def yes_history_of_one(owner):
    out = []
    for post in Post.objects.filter(owner=owner):
        author = Author.objects.get(pk=post.author_id)
        out.append(author.name)
    return out


# The name says many, nothing else does.
def no_only_a_name(rows):
    return [Author.objects.get(pk=row.author_id).name for row in rows]


def no_accounts_of_one(user):
    return [Author.objects.get(pk=a.author_id).name for a in Account.objects.filter(user=user)]


def no_limit():
    return [Author.objects.get(pk=p.author_id).name for p in Post.objects.all()[:20]]


def no_save_remains():
    for post in Post.objects.all():
        author = Author.objects.get(pk=post.author_id)
        post.title = author.name
        post.save()


# Ten milliseconds, next to the query that brought the rows.
def no_blink(posts, banned: list):
    return [p for p in posts if p.author not in banned]


def no_populate_authors():
    out = []
    for post in Post.objects.all():
        out.append(Author.objects.get(pk=post.author_id))
    return out
