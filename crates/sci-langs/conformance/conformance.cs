static int sum_positive(List<int> values)
{
    var total = 0;
    foreach (var value in values)
    {
        if (value > 0)
        {
            total += value;
        }
    }
    return total;
}

static int find_index(List<int> values, int wanted)
{
    var index = 0;
    while (index < values.Count)
    {
        if (values[index] == wanted)
        {
            return index;
        }
        index += 1;
    }
    return -1;
}

static string classify(int score)
{
    if (score >= 90)
    {
        return "high";
    }
    else if (score >= 50)
    {
        return "middle";
    }
    else
    {
        return "low";
    }
}

static bool has_duplicate(List<Item> values)
{
    foreach (var left in values)
    {
        foreach (var right in values)
        {
            if (!ReferenceEquals(left, right) && left == right)
            {
                return true;
            }
        }
    }
    return false;
}

static string join_names(List<User> users, string separator)
{
    List<string> names = [];
    foreach (var user in users)
    {
        names.Add(user.name);
    }
    return string.Join(separator, names);
}

static string read_or_default(string path, string @default)
{
    try
    {
        return load(path);
    }
    catch (IOException)
    {
        return @default;
    }
}

static int clamp(int value, int low, int high)
{
    return value < low ? low : value > high ? high : value;
}

static int apply_twice(Func<int, int> callback, int value)
{
    var first = callback(value);
    var second = callback(first);
    return second;
}
