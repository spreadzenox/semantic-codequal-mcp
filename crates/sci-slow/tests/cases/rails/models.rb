class User < ApplicationRecord
  has_many :posts
  has_many :notes, as: :notable

  def recent_posts_count
    posts.where(recent: true).count
  end

  def last_login_at
    Login.where(user_id: id).maximum(:created_at)
  end

  def kept_login_at
    @kept_login_at ||= Login.where(user_id: id).maximum(:created_at)
  end
end

class Login < ApplicationRecord
end

class Post < ApplicationRecord
end

class Note < ApplicationRecord
end
