<?php

function yes_unique(array $rows)
{
    $seen = [];
    foreach ($rows as $row) {
        if (!in_array($row->id, $seen)) {
            $seen[] = $row->id;
        }
    }
    return count($seen);
}

function yes_merge(array $files)
{
    $all = [];
    foreach ($files as $file) {
        $all = array_merge($all, $file->lines());
    }
    return $all;
}

function yes_query(array $posts)
{
    $out = [];
    foreach ($posts as $post) {
        $user = User::find($post->user_id);
        $out[] = $user->name;
    }
    return $out;
}

// Written in the source.
function no_constant(array $rows)
{
    $n = 0;
    foreach ($rows as $row) {
        if (in_array($row->type, ['a', 'b'])) {
            $n++;
        }
    }
    return $n;
}

// The merge is read at each turn.
function no_read(array $files)
{
    $all = [];
    foreach ($files as $file) {
        $all = array_merge($all, $file->lines());
        show($all);
    }
    return $all;
}

function job($path)
{
    $data = file($path);
    yes_unique($data);
    yes_merge($data);
    yes_query($data);
    no_constant($data);
    no_read($data);
}

class User extends Model
{
}
