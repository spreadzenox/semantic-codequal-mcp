<?php
function yes_hung() {
    $out = [];
    foreach (User::where('active', true)->get() as $user) {
        $out[] = $user->posts()->where('x', 1)->count();
    }
    return $out;
}

function yes_method() {
    $out = [];
    foreach (User::where('active', true)->get() as $user) {
        $out[] = $user->firstLogin();
    }
    return $out;
}

function no_kept() {
    $out = [];
    foreach (User::where('active', true)->get() as $user) {
        $out[] = $user->keptLogin();
    }
    return $out;
}

function no_chunk() {
    User::where('active', true)->chunk(100, function ($users) {
        echo count($users);
    });
}

class PostResource extends JsonResource {
    public function toArray($request) {
        return [
            'writer' => new UserResource($this->writer), // YES
            'editor' => new UserResource($this->whenLoaded('editor')),
            'approver' => $this->draft ? new UserResource($this->writer) : null,
        ];
    }
}

function no_list() {
    return PostResource::collection(Post::where('active', true)->get());
}
