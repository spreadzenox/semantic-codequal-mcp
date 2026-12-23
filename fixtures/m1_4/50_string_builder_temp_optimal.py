def decorate(parts):
    rendered = []
    prefix = "item-"
    for part in parts:
        temp = prefix + part
        rendered.append(temp)
    return "".join(rendered)
