// Preact and htm, bound once. `ui/vendor/` holds both as published, and the page's import map names them.
import { Component, createContext, Fragment, h, render } from 'preact';
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from 'preact/hooks';
import htm from 'htm';

export const html = htm.bind(h);
export { Component, createContext, Fragment, h, render, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState };
