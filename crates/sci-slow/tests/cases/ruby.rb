def yes_seen(records)
  seen = []
  records.each do |record|
    unless seen.include?(record.id)
      seen << record.id
    end
  end
  seen.size
end

def yes_find(orders, customers)
  orders.map do |order|
    customers.find { |c| c.id == order.customer_id }
  end
end

def yes_query(posts)
  posts.map do |post|
    Author.find(post.author_id)
  end
end

def yes_inject(rows)
  rows.inject([]) { |acc, row| acc + [row.name] }
end

# Two values, written here.
def no_constant(records)
  records.select { |r| %w[a b].include?(r.kind) }
end

# A search by primary key in the array of the class, outside any loop.
def no_loop(customers, id)
  customers.find { |c| c.id == id }
end

def job(path)
  data = File.readlines(path)
  yes_seen(data)
  yes_find(data, data)
  yes_query(data)
  yes_inject(data)
  no_constant(data)
end

class Author < ApplicationRecord
end
