<?php
class User extends Model {
    use Notifiable;
    public function posts() { return $this->hasMany(Post::class); }
    public function firstLogin() { return Login::where('user_id', $this->id)->first(); }
    public function keptLogin() { return Cache::remember('k', 60, fn () => Login::where('user_id', $this->id)->first()); }
}
class Post extends Model {
    public function writer() { return $this->belongsTo(User::class); }
    public function editor() { return $this->belongsTo(User::class); }
}
class Login extends Model {}
class Team extends Model {
    protected $appends = ['yes_total'];
    public function members() { return $this->hasMany(User::class); }
    public function getYesTotalAttribute() { return $this->members()->count(); }
    public function getNoTotalAttribute() { return $this->members()->count(); }
}
