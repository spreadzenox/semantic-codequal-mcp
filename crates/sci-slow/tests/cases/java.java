package shop;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.stream.Collectors;
import java.util.Optional;
import java.util.regex.Pattern;

class Cases {
    String yesText(List<String> rows) {
        String text = "";
        for (String row : rows) {
            text += row + ";";
        }
        return text;
    }

    List<Order> yesContains(List<Order> orders, List<String> blockedIds) {
        List<Order> kept = new ArrayList<>();
        for (Order order : orders) {
            if (!blockedIds.contains(order.userId)) {
                kept.add(order);
            }
        }
        return kept;
    }

    List<String> yesJoin(List<Order> orders, List<User> users) {
        List<String> names = new ArrayList<>();
        for (Order order : orders) {
            User user = users.stream().filter(u -> u.id.equals(order.userId)).findFirst().orElse(null);
            names.add(user == null ? null : user.name);
        }
        return names;
    }

    int yesNested(List<Order> orders, List<User> users) {
        int n = 0;
        for (Order order : orders) {
            for (User user : users) {
                if (user.id.equals(order.userId)) {
                    n += user.name.length();
                }
            }
        }
        return n;
    }

    List<String> yesSeen(List<String> ids) {
        List<String> seen = new ArrayList<>();
        for (String id : ids) {
            if (!seen.contains(id)) {
                seen.add(id);
            }
        }
        return seen;
    }

    // A set answers directly.
    int noSet(List<Order> orders, Set<String> blockedIds) {
        int n = 0;
        for (Order order : orders) {
            if (blockedIds.contains(order.userId)) n++;
        }
        return n;
    }

    // A number, not a text.
    int noSum(List<Integer> rows) {
        int total = 0;
        for (int row : rows) {
            total += row;
        }
        return total;
    }

    // The builder is already there.
    String noBuilder(List<String> rows) {
        StringBuilder out = new StringBuilder();
        for (String row : rows) {
            out.append(row);
        }
        return out.toString();
    }

    List<Order> yesQuery(List<User> users) {
        List<Order> found = new ArrayList<>();
        for (User user : users) {
            found.add(orderRepository.findById(user.orderId));
        }
        return found;
    }

    Optional<Boolean> noOptionalMap(Optional<Integer> x) {
        return x.map(i -> Pattern.compile("^a$").matcher(i.toString()).matches());
    }

    List<Boolean> yesStreamMap(List<Integer> xs) {
        return xs.stream().map(i -> Pattern.compile("^a$").matcher(i.toString()).matches()).toList();
    }

    void job(java.nio.file.Path path) throws java.io.IOException {
        List<String> lines = java.nio.file.Files.readAllLines(path);
        List<Order> orders = lines.stream().map(l -> new Order(l)).collect(Collectors.toList());
        List<User> users = lines.stream().map(l -> new User(l)).collect(Collectors.toList());
        yesText(lines);
        yesContains(orders, lines);
        yesJoin(orders, users);
        yesNested(orders, users);
        yesSeen(lines);
        noSet(orders, new HashSet<>(lines));
        noSum(lines.stream().map(l -> l.length()).collect(Collectors.toList()));
        noBuilder(lines);
        yesQuery(users);
    }
}
