package shop;

import java.util.List;
import java.util.Map;
import java.util.function.Function;

public abstract class Basket<T extends Item & Comparable<T>> extends Holder<T> implements Iterable<T> {
    public static final int MOST = 10;
    protected final Map<String, List<? extends T>> byName;
    private int hidden;

    protected Basket(Map<String, List<? extends T>> byName) {
        this.byName = byName;
    }

    public <R> List<R> each(Function<? super T, ? extends R> what, String... names) throws java.io.IOException {
        return null;
    }

    public abstract T[] all(int[][] places, long at);

    public static Entry<String> entry(Map.Entry<String, Integer> from) {
        return null;
    }

    void inside() {}

    public class Shelf {
        public Shelf(int width) {}
        public T first() { return null; }
    }

    public static class Entry<K> {
        public K key() { return null; }
    }

    public enum Size {
        SMALL, LARGE { @Override public int liters() { return 9; } };
        public int liters() { return 1; }
    }

    public interface Rule {
        boolean holds(Item item);
        default Rule not() { return null; }
        static Rule none() { return null; }
    }

    public @interface Told {
        String by() default "";
    }
}

class Holder<T> {
    public T held() { return null; }
}
