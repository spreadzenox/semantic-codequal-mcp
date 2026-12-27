class Report
  def yes_count
    User.where(active: true).map { |user| [user.name, user.posts.count] }
  end

  def yes_own_relation
    User.where(active: true).map { |user| user.recent_posts_count }
  end

  def yes_own_key
    User.where(active: true).each { |user| puts user.last_login_at }
  end

  def no_kept
    User.where(active: true).each { |user| puts user.kept_login_at }
  end

  # The name of the other side says `notable_id`, not `user_id`.
  def no_polymorphic
    User.where(active: true).map { |user| user.notes.count }
  end

  def no_batches
    User.where(active: true).in_batches { |users| puts users.count }
  end
end
