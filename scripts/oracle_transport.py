#!/usr/bin/env python3
"""Validate lossless reference observations; this is not a Suss result decoder."""
import re

PIN = 'c4295f303100bbf5afac449242d30bca1126f1a1'
IDS = ('condition-once', 'argument-order', 'binary64-rounding', 'negative-zero',
       'positive-infinity', 'nan', 'utf16-surrogate', 'utf16-pair', 'nested-values',
       'reduce-empty', 'variadic-arity', 'exception-effect', 'throw-string', 'throw-nil', 'throw-map', 'throw-finally')


def fields(value, expected):
    if not isinstance(value, dict) or set(value) != set(expected.split()):
        raise ValueError('missing/unknown transport fields')


def value(node, depth=0):
    if depth > 128 or not isinstance(node, dict):
        raise ValueError('invalid/oversized tagged value')
    tag = node.get('tag')
    if tag == 'nil':
        fields(node, 'tag')
    elif tag == 'bool':
        fields(node, 'tag value')
        if type(node['value']) is not bool:
            raise ValueError('invalid Boolean')
    elif tag == 'f64':
        fields(node, 'tag bits')
        if not isinstance(node['bits'], str) or not re.fullmatch('[0-9a-f]{16}', node['bits']):
            raise ValueError('invalid binary64 bits')
    elif tag == 'long':
        fields(node, 'tag value')
        if not isinstance(node['value'], str) or not re.fullmatch('-?(0|[1-9][0-9]*)', node['value']) \
                or not -2 ** 63 <= int(node['value']) < 2 ** 63:
            raise ValueError('invalid long')
    elif tag == 'string':
        fields(node, 'tag units')
        if not isinstance(node['units'], list) or any(type(n) is not int or not 0 <= n <= 65535 for n in node['units']):
            raise ValueError('invalid UTF-16 units')
    elif tag == 'exception-info':
        fields(node, 'tag data message cause')
        for key in ('data', 'message', 'cause'):
            value(node[key], depth + 1)
        if node['message']['tag'] != 'string':
            raise ValueError('invalid ExceptionInfo message')
    elif tag in ('keyword', 'symbol'):
        fields(node, 'tag namespace name')
        value(node['namespace'], depth + 1)
        value(node['name'], depth + 1)
        if node['namespace']['tag'] not in ('nil', 'string') or node['name']['tag'] != 'string':
            raise ValueError('invalid identifier')
    elif tag in ('vector', 'seq', 'set', 'map'):
        key = 'entries' if tag == 'map' else 'items'
        fields(node, 'tag ' + key)
        if not isinstance(node[key], list):
            raise ValueError('invalid collection')
        for item in node[key]:
            if tag == 'map':
                if not isinstance(item, list) or len(item) != 2:
                    raise ValueError('invalid map entry')
                for element in item:
                    value(element, depth + 1)
            else:
                value(item, depth + 1)
    else:
        raise ValueError(f'unknown transport tag {tag}')


def unique(pairs):
    result = {}
    for key, item in pairs:
        if key in result:
            raise ValueError('duplicate JSON key')
        result[key] = item
    return result
