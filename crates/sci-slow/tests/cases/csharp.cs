using System.Collections.Generic;
using System.Linq;

class Cases
{
    public string YesText(List<string> rows)
    {
        var text = "";
        foreach (var row in rows)
        {
            text += row + ";";
        }
        return text;
    }

    public List<Order> YesContains(List<Order> orders, List<string> blockedIds)
    {
        var kept = new List<Order>();
        foreach (var order in orders)
        {
            if (!blockedIds.Contains(order.UserId))
            {
                kept.Add(order);
            }
        }
        return kept;
    }

    public List<string> YesJoin(List<Order> orders, List<User> users)
    {
        var names = new List<string>();
        foreach (var order in orders)
        {
            var user = users.FirstOrDefault(u => u.Id == order.UserId);
            names.Add(user?.Name);
        }
        return names;
    }

    // A set answers directly.
    public int NoSet(List<Order> orders, HashSet<string> blockedIds)
    {
        var n = 0;
        foreach (var order in orders)
        {
            if (blockedIds.Contains(order.UserId)) n++;
        }
        return n;
    }

    // A number, not a text.
    public int NoSum(List<int> rows)
    {
        var total = 0;
        foreach (var row in rows) { total += row; }
        return total;
    }

    public async Task YesSave(List<Order> orders)
    {
        foreach (var order in orders)
        {
            _context.Orders.Add(order);
            await _context.SaveChangesAsync();
        }
    }

    public void Job(string path)
    {
        var lines = File.ReadAllLines(path);
        var orders = lines.Select(l => new Order(l)).ToList();
        var users = lines.Select(l => new User(l)).ToList();
        YesText(lines.ToList());
        YesContains(orders, lines.ToList());
        YesJoin(orders, users);
        NoSet(orders, lines.ToHashSet());
        NoSum(lines.Select(l => l.Length).ToList());
    }
}
